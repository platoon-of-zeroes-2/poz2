//! Milestone 55: JD's M55 playtest (BUG-096 to BUG-108), the simulation side.
//!
//! Live tests read the installed game (`/mnt/games/.../Company of Heroes 2`, patch
//! 4.0.24336.0) and return early when it is not mounted; the offline tests always run.
use poz2_map::portable_math::PortableMath;
use crate::*;
use crate::combat::friendly_fire::{
    banded_friendly_fire_override, DEMOLITION_FRIENDLY_FIRE, FriendlyFireBands,
    RETAIL_FRIENDLY_FIRE,
};
use crate::combat::minimum_range::legacy_rifle_grenade_min_range;
use crate::combat::ordnance_classes::{classify_ordnance, classify_weapon_stem, OrdnanceClass};
use crate::commanders::directional_air_strikes::{
    directional_air_strike, AircraftKind, DIRECTIONAL_AIR_STRIKES, M55State, MAX_STRIKE_IMPACTS,
};
use crate::vehicles::vehicle_crushing::crush_immune;
use crate::visibility::fog_of_war::SightSource;
use poz2_rgd::{RgdTable, RgdValue, rgd_key_hash};

type Live = crate::combat::veterancy_and_ballistics_tests::Live;

fn rich(mut w: SimWorld) -> SimWorld {
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w
}

fn offline_world(f0: Faction, f1: Faction) -> SimWorld {
    rich(SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 5555,
            players: vec![(0, f0), (1, f1)],
        },
    ))
}

fn live_pair(f0: Faction, f1: Faction) -> Option<(Live, SimWorld)> {
    let l = crate::combat::veterancy_and_ballistics_tests::live()?;
    let w = rich(SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        l.db.clone(),
        &MatchSetup {
            seed: 5555,
            players: vec![(0, f0), (1, f1)],
        },
    ));
    Some((l, w))
}

fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.target_pos = None;
    sq.waypoints.clear();
    sq.cur_speed = 0.0;
    sq.retreating = false;
    sq.desired_facing = None;
}

fn steps(w: &mut SimWorld, n: u32) {
    for _ in 0..n {
        w.step();
    }
}

fn secs(s: f32) -> u32 {
    (s * SIM_TICK_HZ as f32).round() as u32
}

fn sandbag(id: u32, team: TeamId, x: f32, z: f32, yaw: f32) -> FieldDefense {
    let max_hp = FieldDefenseKind::Sandbags.max_hp();
    FieldDefense {
        id,
        owner: team as PlayerId,
        team,
        faction: Faction::Soviet,
        kind: FieldDefenseKind::Sandbags,
        x,
        z,
        yaw,
        hp: max_hp,
        max_hp,
        build_progress: 1.0,
        build_time_secs: 0.0,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: BunkerUpgrade::None,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    }
}

// ---- archive helpers ------------------------------------------------------------------

fn find_value<'a>(t: &'a RgdTable, key: &str) -> Option<&'a RgdValue> {
    let h = rgd_key_hash(key);
    for e in &t.entries {
        if e.key_hash == h {
            return Some(&e.value);
        }
    }
    t.entries.iter().find_map(|e| match &e.value {
        RgdValue::Table(c) | RgdValue::List(c) => find_value(c, key),
        _ => None,
    })
}

/// The table holding `key` as a direct child (depth first).
fn parent_of<'a>(t: &'a RgdTable, key: &str) -> Option<&'a RgdTable> {
    let h = rgd_key_hash(key);
    if t.entries.iter().any(|e| e.key_hash == h) {
        return Some(t);
    }
    t.entries.iter().find_map(|e| match &e.value {
        RgdValue::Table(c) | RgdValue::List(c) => parent_of(c, key),
        _ => None,
    })
}

fn f(t: &RgdTable, path: &[&str]) -> f32 {
    t.get_path(path).and_then(RgdValue::as_f32).unwrap_or(0.0)
}

fn every_string<'a>(t: &'a RgdTable, out: &mut Vec<&'a str>) {
    for e in &t.entries {
        match &e.value {
            RgdValue::String(s) | RgdValue::WString(s) => out.push(s),
            RgdValue::Table(c) | RgdValue::List(c) => every_string(c, out),
            _ => {}
        }
    }
}

fn ability_path(l: &Live, stem: &str) -> String {
    let want = format!("/{stem}.rgd");
    l.vfs
        .iter()
        .map(|e| e.vfs_path.clone())
        .find(|p| p.starts_with("attrib/abilities/") && p.ends_with(&want))
        .unwrap_or_else(|| panic!("{stem}: no ability file"))
}

/// The aircraft entity an air-strike squad flies (its first ebps loadout entry).
fn aircraft_ebps(l: &Live, squad: &str) -> poz2_rgd::RgdFile {
    let sbps = l.rgd(&l.sbps[squad]);
    let mut strings = Vec::new();
    every_string(&sbps.root, &mut strings);
    let ebp = strings
        .iter()
        .find_map(|s| {
            let stem = s.rsplit(['\\', '/']).next()?.trim_end_matches(".lua");
            l.ebps.get(stem)
        })
        .unwrap_or_else(|| panic!("{squad}: no aircraft ebps"));
    l.rgd(ebp)
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 * b.abs().max(1.0)
}

// =======================================================================================
// BUG-096: directional air strikes
// =======================================================================================

#[test]
fn live_directional_air_strikes_match_the_archive() {
    let Some(l) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let mut bad = Vec::new();
    for s in DIRECTIONAL_AIR_STRIKES {
        let a = l.rgd(&ability_path(&l, s.ability));
        let dir = find_value(&a.root, "ui_direction_requirement").and_then(RgdValue::as_str);
        if dir != Some("directional") {
            bad.push(format!("{}: direction {dir:?}", s.ability));
        }
        let strike = find_value(&a.root, "air_strike_action")
            .and_then(RgdValue::as_table)
            .expect("air strike");
        let squad = strike
            .get("aircraft_squad_name")
            .and_then(RgdValue::as_str)
            .unwrap_or("");
        if squad != s.aircraft_squad {
            bad.push(format!(
                "{}: aircraft {squad} vs {}",
                s.ability, s.aircraft_squad
            ));
        }
        let info = strike
            .get("attack_info")
            .and_then(RgdValue::as_table)
            .expect("attack_info");
        for (key, want) in [
            ("target_attack_distance", s.approach_distance_m),
            ("target_attack_time_sec", s.attack_time_secs),
            ("target_lead_in_distance", s.lead_in_m),
            ("target_lead_out_distance", s.lead_out_m),
            ("attack_sway_width", s.sway_width_m),
            ("attack_sway_frequency", s.sway_hz),
        ] {
            let got = f(info, &[key]);
            if !close(got, want) {
                bad.push(format!("{}: {key} {got} vs {want}", s.ability));
            }
        }
        // The `delay` action that wraps the strike.
        let delay = parent_of(&a.root, "delayed_actions").map_or(0.0, |t| f(t, &["delay"]));
        if !close(delay, s.delay_secs) {
            bad.push(format!("{}: delay {delay} vs {}", s.ability, s.delay_secs));
        }
        // Squad abilities carry their own cost; commander rows are checked by the table.
        let mun = f(&a.root, &["ability_bag", "cost", "munition"]);
        if mun > 0.0 && !close(mun, s.cost_mun) {
            bad.push(format!("{}: munitions {mun} vs {}", s.ability, s.cost_mun));
        }
        let aircraft = aircraft_ebps(&l, s.aircraft_squad);
        let speed = find_value(&aircraft.root, "flight_ext")
            .and_then(RgdValue::as_table)
            .map(|t| (f(t, &["speed"]), f(t, &["preferred_height_dive"])));
        if let Some((speed, dive)) = speed {
            if !close(speed, s.speed) || !close(dive, s.dive_height_m) {
                bad.push(format!(
                    "{}: flight {speed}/{dive} vs {}/{}",
                    s.ability, s.speed, s.dive_height_m
                ));
            }
        } else {
            bad.push(format!("{}: no flight_ext", s.ability));
        }
        let w = l.rgd(
            l.weapons
                .get(s.weapon)
                .unwrap_or_else(|| panic!("{}: no weapon", s.weapon)),
        );
        let bag = w
            .root
            .get("weapon_bag")
            .and_then(RgdValue::as_table)
            .expect("weapon_bag");
        let has_ff = bag
            .get_path(&["area_effect", "has_friendly_fire"])
            .and_then(RgdValue::as_bool)
            .unwrap_or(false);
        let ff = if has_ff {
            f(bag, &["area_effect", "damage_friendly", "near"])
        } else {
            0.0
        };
        let burst = bag
            .get_path(&["burst", "can_burst"])
            .and_then(RgdValue::as_bool)
            .unwrap_or(false);
        let mut checks = vec![
            ("damage", f(bag, &["damage", "max"]), s.damage),
            (
                "radius",
                f(bag, &["area_effect", "area_info", "radius"]),
                s.aoe_radius_m,
            ),
            ("friendly fire", ff, s.friendly_fire),
            (
                "penetration",
                f(bag, &["penetration", "near"]),
                s.penetration,
            ),
            (
                "suppression",
                f(bag, &["suppression", "amount"]),
                s.suppression,
            ),
        ];
        if burst {
            let dur = (f(bag, &["burst", "duration", "min"])
                + f(bag, &["burst", "duration", "max"]))
                * 0.5;
            checks.push((
                "rate of fire",
                f(bag, &["burst", "rate_of_fire", "max"]),
                s.rate_of_fire,
            ));
            checks.push(("burst", dur, s.burst_secs));
        }
        for (what, got, want) in checks {
            if !close(got, want) {
                bad.push(format!(
                    "{} / {}: {what} {got} vs {want}",
                    s.ability, s.weapon
                ));
            }
        }
    }
    assert!(bad.is_empty(), "archive mismatches:\n{}", bad.join("\n"));
}

#[test]
fn live_il2_strafe_is_the_guards_vet_ability_and_flies_the_drag() {
    let Some((_l, mut w)) = live_pair(Faction::Soviet, Faction::Wehrmacht) else {
        return;
    };
    let kit = w
        .stats
        .squad_kits
        .get("guards_airbourne_mp")
        .expect("Guards Airborne kit");
    let ab = kit
        .ability("il-2_supression_strafe")
        .expect("IL-2 strafe on the kit")
        .clone();
    assert_eq!(
        (ab.cost_mun, ab.recharge_secs, ab.range_max),
        (45.0, 80.0, 40.0)
    );
    let spec = directional_air_strike("il-2_supression_strafe").unwrap();
    assert_eq!(
        (spec.lead_in_m, spec.lead_out_m, spec.sway_width_m),
        (8.0, 10.0, 2.0)
    );
    assert_eq!(spec.corridor_len_m(), 18.0);
    assert_eq!(spec.corridor_half_width_m(), 7.0);

    let id = w.spawn_squad(0, SquadRole::EliteInfantry).unwrap();
    w.squads.get_mut(&id).unwrap().retail_squad = "guards_airbourne_mp".into();
    w.squads.get_mut(&id).unwrap().vet_level = 1;
    put(&mut w, id, -20.0, 0.0);
    let g0 = w.grenades.len();
    // Aim 20 m east of the squad, dragged north.
    w.apply_commands(
        0,
        &[SimCommand::ActivateSquadAbility {
            squad_id: id,
            ability_stem: "il-2_supression_strafe".into(),
            target_x: 0.0,
            target_z: 0.0,
            target_squad: None,
            end_x: Some(0.0),
            end_z: Some(10.0),
        }],
    );
    steps(&mut w, 2);
    let strike = w
        .active_directional_strikes()
        .first()
        .cloned()
        .expect("the IL-2 is in the air");
    assert!(
        strike.heading_rad.abs() < 1e-4,
        "flies the drag (north), got {}",
        strike.heading_rad
    );
    assert_eq!(strike.corridor_len_m, 18.0);
    let rounds: Vec<_> = w.grenades[g0..].to_vec();
    assert_eq!(
        rounds.len() as u32,
        spec.total_rounds().min(MAX_STRIKE_IMPACTS)
    );
    for g in &rounds {
        assert!(
            strike.corridor_contains(g.target_x, g.target_z),
            "({}, {}) in the corridor",
            g.target_x,
            g.target_z
        );
        assert!(g.fuse_total >= spec.first_impact_secs() - 0.2);
    }
}

fn il2_commander_slot(w: &mut SimWorld) -> u8 {
    let commander = RETAIL_COMMANDERS
        .iter()
        .find(|c| {
            c.faction == Faction::Soviet
                && c.doctrine()
                    .iter()
                    .any(|r| r.abilities.contains(&"il-2_sturmovik_attack_advanced"))
        })
        .expect("a Soviet commander with the IL-2 Strafing Run");
    w.set_player_retail_commanders(0, [Some(commander.server_id), None, None]);
    w.apply_commands(
        0,
        &[SimCommand::SelectRetailCommander {
            server_id: commander.server_id,
        }],
    );
    w.players[0].command_points = 30;
    commander
        .doctrine()
        .iter()
        .position(|r| r.abilities.contains(&"il-2_sturmovik_attack_advanced"))
        .unwrap() as u8
}

#[test]
fn a_commander_strafe_is_directional_and_lands_along_the_heading() {
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    let slot = il2_commander_slot(&mut w);
    let spec = w
        .ability_is_directional_air_strike(0, slot)
        .expect("directional");
    assert_eq!(spec.ability, "il-2_sturmovik_attack_advanced");
    assert_eq!(spec.corridor_len_m(), 30.0);
    // Other slots are not.
    let others = (0..5u8)
        .filter(|&s| s != slot)
        .filter(|&s| w.ability_is_directional_air_strike(0, s).is_some())
        .count();
    assert!(others <= 1, "at most one other strike row");
    // A spotter so the target is in sight.
    let eye = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, eye, 0.0, -10.0);
    steps(&mut w, 2);
    let mun0 = w.players[0].resources.munitions;
    let heading = std::f32::consts::FRAC_PI_2; // flying east (+x)
    w.apply_commands(
        0,
        &[SimCommand::CallOffMapDirectional {
            slot,
            x: 0.0,
            z: 0.0,
            heading_rad: heading,
        }],
    );
    assert!(w.players[0].resources.munitions < mun0, "paid");
    let strike = w
        .active_directional_strikes()
        .first()
        .cloned()
        .expect("strike launched");
    assert!((strike.heading_rad - heading).abs() < 1e-5);
    assert_eq!(strike.aircraft_kind, AircraftKind::Il2);
    let (sx, _) = strike.corridor_start();
    let (ex, _) = strike.corridor_end();
    assert!(
        (sx + 15.0).abs() < 1e-3 && (ex - 15.0).abs() < 1e-3,
        "lead-in 15 / lead-out 15 along +x"
    );
    let rounds: Vec<_> = w
        .grenades
        .iter()
        .filter(|g| w.m55.grenade_classes.contains_key(&g.id))
        .cloned()
        .collect();
    assert!(!rounds.is_empty());
    for g in &rounds {
        assert!(
            g.target_z.abs() <= strike.corridor_half_width_m + 1e-3,
            "lateral {}",
            g.target_z
        );
        assert!((-15.0..=15.0).contains(&g.target_x));
    }
    // Ordered along the heading in time: earlier fuses land further west.
    let mut by_fuse = rounds.clone();
    by_fuse.sort_by(|a, b| a.fuse_total.total_cmp(&b.fuse_total));
    assert!(
        by_fuse
            .windows(2)
            .all(|p| p[0].target_x <= p[1].target_x + 1e-3)
    );
    // The run is over a second after its last round.
    let total = strike.last_impact_secs + 1.5;
    steps(&mut w, secs(total));
    assert!(w.active_directional_strikes().is_empty());
    assert!(
        w.grenades
            .iter()
            .all(|g| !w.m55.grenade_classes.contains_key(&g.id))
    );
}

#[test]
fn the_directional_drag_and_a_plain_click_both_fly_the_strike() {
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    let slot = il2_commander_slot(&mut w);
    let eye = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, eye, 0.0, -10.0);
    steps(&mut w, 2);
    w.apply_commands(
        0,
        &[SimCommand::UseDirectionalCommanderAbility {
            slot,
            start_x: 0.0,
            start_z: 0.0,
            end_x: 0.0,
            end_z: -20.0,
        }],
    );
    let s = w
        .active_directional_strikes()
        .first()
        .cloned()
        .expect("strike");
    assert!(
        (s.heading_rad.abs() - std::f32::consts::PI).abs() < 1e-4,
        "south, got {}",
        s.heading_rad
    );
    assert_eq!((s.x, s.z), (0.0, 0.0), "centred on the click");
    // A plain click comes in from the caster's HQ (west, at x = -80): heading east.
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    let slot = il2_commander_slot(&mut w);
    let eye = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, eye, 0.0, -10.0);
    steps(&mut w, 2);
    w.apply_commands(
        0,
        &[SimCommand::UseRetailCommanderAbility {
            slot,
            x: 0.0,
            z: 0.0,
        }],
    );
    let s = w
        .active_directional_strikes()
        .first()
        .cloned()
        .expect("strike");
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    assert!((s.heading_rad - (0.0 - hx).patan2(0.0 - hz)).abs() < 1e-4);
}

#[test]
fn directional_commands_are_not_squad_orders_and_hash() {
    for cmd in [
        SimCommand::CallOffMapDirectional {
            slot: 1,
            x: 0.0,
            z: 0.0,
            heading_rad: 1.0,
        },
        SimCommand::SetAutoVault { enabled: true },
    ] {
        assert_eq!(cmd.squad_id(), None);
        assert!(!cmd.replaces_squad_order());
    }
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    let h0 = w.state_hash();
    let spec = *directional_air_strike("usf_strafing_run").unwrap();
    w.launch_directional_strike(0, &spec, "P-47 Strafing Run", (0.0, 0.0), 0.3);
    assert_ne!(w.state_hash(), h0, "a strike in the air is lockstep state");
    assert_eq!(
        w.active_directional_strikes()[0].aircraft_kind,
        AircraftKind::P47
    );
}

// =======================================================================================
// BUG-097: ordnance classes
// =======================================================================================

#[test]
fn ordnance_is_classed_by_retail_yield() {
    use OrdnanceClass as O;
    for (name, want) in [
        ("Demolition Charge", O::Colossal),
        ("DEMOLITION CHARGE", O::Colossal),
        ("B-4 203mm Howitzer", O::Colossal),
        ("Katyusha Rocket Barrage", O::RocketSalvo),
        ("Walking Stuka Rocket Barrage", O::RocketSalvo),
        ("ML-20 152mm Howitzer", O::HeavyArtillery),
        ("leFH 18 Barrage", O::HeavyArtillery),
        ("ZiS-3 76mm", O::CannonShell),
        ("Teller Mine", O::SatchelOrMine),
        ("Satchel Charge", O::SatchelOrMine),
        ("82mm Mortar", O::MortarOrGrenade),
        ("Frag Grenade", O::MortarOrGrenade),
    ] {
        assert_eq!(classify_ordnance(name, None, 0.0, 0.0), want, "{name}");
    }
    assert_eq!(
        classify_ordnance("", Some(GrenadePayload::SatchelCharge), 0.0, 0.0),
        O::SatchelOrMine
    );
    assert_eq!(classify_ordnance("", None, 400.0, 3.0), O::Colossal);
    assert_eq!(
        classify_weapon_stem("kar98k_grenadier_mp"),
        Some(O::SmallArms)
    );
    assert_eq!(
        classify_weapon_stem("zis_3_76mm_at_gun_mp"),
        Some(O::CannonShell)
    );
    assert_eq!(
        classify_weapon_stem("katyusha_bm_13_16_rocket_mp"),
        Some(O::RocketSalvo)
    );
    assert_eq!(classify_weapon_stem(""), None);
    // Every directional strike has a class; the bombers are the heaviest.
    assert_eq!(
        directional_air_strike("strategic_bombing_mp")
            .unwrap()
            .ordnance_class(),
        O::Colossal
    );
    assert_eq!(
        directional_air_strike("il-2_anti_tank_rockets")
            .unwrap()
            .ordnance_class(),
        O::RocketSalvo
    );
    assert_eq!(
        directional_air_strike("stuka_aerial_superiority_strafing_run")
            .unwrap()
            .ordnance_class(),
        O::SmallArms
    );
}

#[test]
fn blasts_report_their_class_each_tick() {
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    let spec = *directional_air_strike("stuka_fragmentation_bomb").unwrap();
    w.launch_directional_strike(1, &spec, "Fragmentation Bomb", (0.0, 40.0), 0.0);
    let ids: Vec<u32> = w.grenades.iter().map(|g| g.id).collect();
    assert!(
        ids.iter()
            .all(|id| w.grenade_ordnance_class(*id) == Some(OrdnanceClass::HeavyArtillery))
    );
    let mut seen = Vec::new();
    for _ in 0..secs(spec.first_impact_secs() + spec.attack_time_secs + 1.0) {
        w.step();
        seen.extend(w.last_explosion_classes().iter().map(|e| e.class));
    }
    assert!(!seen.is_empty(), "the bombs went off");
    assert!(seen.iter().all(|c| *c == OrdnanceClass::HeavyArtillery));
    // Cleared each tick.
    w.step();
    assert!(w.last_explosion_classes().is_empty());
    assert_eq!(w.last_shot_ordnance_classes().len(), w.last_shots.len());
}

// =======================================================================================
// BUG-098: no crushing retreating infantry
// =======================================================================================

fn drive_over_retreating(w: &mut SimWorld, tank: SquadId, inf: SquadId) -> u32 {
    put(w, tank, 0.0, -30.0);
    put(w, inf, 0.0, 0.0);
    for id in [tank, inf] {
        w.squads.get_mut(&id).unwrap().hold_fire = true;
    }
    w.squads.get_mut(&tank).unwrap().facing_yaw = 0.0;
    let owner = w.squads[&tank].owner;
    w.apply_commands(
        owner,
        &[SimCommand::Move {
            squad_id: tank,
            x: 0.0,
            z: 30.0,
            facing: None,
        }],
    );
    let models0 = w.squads[&inf].models;
    for _ in 0..160 {
        if let Some(sq) = w.squads.get_mut(&inf) {
            sq.retreating = true;
            sq.target_pos = None;
            sq.waypoints.clear();
            sq.suppression = 1.0;
            sq.suppression_status = SuppressionStatus::Pinned;
        }
        w.squads.get_mut(&tank).unwrap().coax_mg_cd = 1000.0;
        w.step();
    }
    assert!(w.squads[&tank].z > 10.0, "the tank drove through the squad");
    models0 - w.squads.get(&inf).map_or(0, |s| s.models)
}

#[test]
fn retreating_infantry_is_never_crushed() {
    for heavy in [SquadRole::LightTank, SquadRole::TankDestroyer] {
        let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
        let tank = w.spawn_squad(1, heavy).unwrap();
        let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        assert!(w.squads[&tank].can_crush_infantry());
        assert_eq!(drive_over_retreating(&mut w, tank, inf), 0, "{heavy:?}");
    }
    let sq = {
        let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
        let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        w.squads[&id].clone()
    };
    assert!(!crush_immune(&sq));
    assert!(crush_immune(&Squad {
        retreating: true,
        ..sq.clone()
    }));
}

#[test]
fn live_panther_tiger_and_t34_kill_nobody_retreating() {
    let Some((l, _)) = live_pair(Faction::Soviet, Faction::Wehrmacht) else {
        return;
    };
    for (owner, stem) in [
        (1u8, "panther_squad_mp"),
        (1, "tiger_squad_mp"),
        (0, "t_34_76_squad_mp"),
    ] {
        let (_, mut w) = live_pair(Faction::Soviet, Faction::Wehrmacht).unwrap();
        let tank = w.spawn_blueprint(owner, l.blueprint(stem)).expect(stem);
        let inf = w.spawn_squad(1 - owner, SquadRole::LineInfantry).unwrap();
        assert!(w.squads[&tank].can_crush_infantry(), "{stem} crushes");
        assert_eq!(
            drive_over_retreating(&mut w, tank, inf),
            0,
            "{stem} spared the retreating squad"
        );
    }
}

// =======================================================================================
// BUG-100: fog of war, one source of truth
// =======================================================================================

#[test]
fn squad_visibility_is_exactly_point_visibility() {
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    let eye = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, eye, 0.0, 0.0);
    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    let mut disagreements = Vec::new();
    for gx in -8..=8 {
        for gz in -8..=8 {
            let (x, z) = (gx as f32 * 6.0, gz as f32 * 6.0);
            put(&mut w, foe, x, z);
            let sq = w.squads.get_mut(&foe).unwrap();
            sq.firing_reveal_ticks = 0;
            sq.stealthed = false;
            if w.is_squad_visible_to_team(foe, 0) != w.is_point_revealed_to_team(0, x, z) {
                disagreements.push((x, z));
            }
        }
    }
    assert!(disagreements.is_empty(), "{disagreements:?}");
    // Smoke between them hides the squad and the ground alike.
    put(&mut w, foe, 0.0, 20.0);
    assert!(w.is_squad_visible_to_team(foe, 0));
    w.smoke_clouds.push(SmokeCloud {
        id: 9_999,
        x: 0.0,
        z: 10.0,
        radius: 4.0,
        remaining_secs: 30.0,
    });
    assert!(
        !w.is_point_revealed_to_team(0, 0.0, 20.0),
        "smoke cuts ground sight"
    );
    assert!(
        !w.is_squad_visible_to_team(foe, 0),
        "and the squad behind it"
    );
}

#[test]
fn team_sight_circles_cover_every_revealed_point() {
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    let eye = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, eye, 10.0, 30.0);
    let circles = w.team_sight_circles(0);
    assert!(circles.iter().any(|c| c.source == SightSource::Squad));
    assert!(
        circles
            .iter()
            .any(|c| c.source == SightSource::Headquarters)
    );
    assert!(
        w.team_sight_circles(1)
            .iter()
            .all(|c| dist_sq(c.x, c.z, 10.0, 30.0) > 1.0 || c.source != SightSource::Squad)
    );
    for gx in -20..=20 {
        for gz in -20..=20 {
            let (x, z) = (gx as f32 * 6.0, gz as f32 * 6.0);
            if w.is_point_revealed_to_team(0, x, z) {
                assert!(
                    circles
                        .iter()
                        .any(|c| dist_sq(c.x, c.z, x, z) <= c.radius * c.radius + 1e-3),
                    "({x}, {z}) revealed outside every circle"
                );
            }
        }
    }
}

#[test]
fn base_medics_in_fog_are_not_shot() {
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    if w.attendants.iter().all(|a| !a.alive) {
        return;
    }
    let a = w
        .attendants
        .iter()
        .find(|a| a.alive && a.team == 1)
        .cloned();
    let Some(a) = a else {
        return;
    };
    // A rifle squad just inside rifle range but with its sight cut by smoke.
    let sh = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, sh, a.x - 20.0, a.z);
    w.smoke_clouds.push(SmokeCloud {
        id: 9_998,
        x: a.x - 10.0,
        z: a.z,
        radius: 5.0,
        remaining_secs: 30.0,
    });
    assert!(!w.is_point_visible_to_team(0, a.x, a.z));
    let hp0 = a.hp;
    w.fire_at_attendants();
    let after = w
        .attendants
        .iter()
        .find(|b| b.x == a.x && b.z == a.z)
        .map_or(hp0, |b| b.hp);
    assert_eq!(after, hp0, "no shot into the fog");
}

// =======================================================================================
// BUG-101: veterancy progress
// =======================================================================================

#[test]
fn vet_progress_tracks_the_current_tier() {
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let p = w.squad_vet_progress(id).unwrap();
    assert_eq!((p.vet_level, p.cur_xp, p.tier_start_xp), (0, 0.0, 0.0));
    assert_eq!(p.fraction_0_to_1, 0.0);
    let first = p.tier_end_xp;
    assert!(first > 0.0);
    w.award_squad_vet_xp(id, first * 0.5);
    let p = w.squad_vet_progress(id).unwrap();
    assert!((p.fraction_0_to_1 - 0.5).abs() < 1e-3, "{p:?}");
    w.award_squad_vet_xp(id, first * 0.6);
    let p = w.squad_vet_progress(id).unwrap();
    assert_eq!(p.vet_level, 1, "{p:?}");
    assert_eq!(p.tier_start_xp, first);
    assert!(p.fraction_0_to_1 > 0.0 && p.fraction_0_to_1 < 1.0);
    w.award_squad_vet_xp(id, 1.0e6);
    let p = w.squad_vet_progress(id).unwrap();
    assert!(
        p.is_max_vet && p.fraction_0_to_1 == 1.0 && p.vet_level == p.max_vet,
        "{p:?}"
    );
    assert_eq!(w.squad_vet_progress(999_999), None);
}

#[test]
fn live_vet_xp_matches_tuning_and_every_army_levels() {
    let Some((l, _)) = live_pair(Faction::Soviet, Faction::Wehrmacht) else {
        return;
    };
    let tuning = l.rgd("attrib/tuning/tuning.rgd");
    let deal = find_value(&tuning.root, "deal_damage_xp_multiplier").and_then(RgdValue::as_f32);
    let take = find_value(&tuning.root, "take_damage_xp_multiplier").and_then(RgdValue::as_f32);
    assert_eq!(deal, Some(l.db.tuning.deal_damage_xp), "retail deal-damage XP");
    assert_eq!(take, Some(l.db.tuning.take_damage_xp), "retail take-damage XP");
    let res = parent_of(&tuning.root, "resource_multiplier")
        .and_then(|t| t.get("resource_multiplier"))
        .and_then(RgdValue::as_table)
        .expect("resource_multiplier");
    assert_eq!(f(res, &["manpower"]), l.db.tuning.xp_per_manpower);
    assert_eq!(f(res, &["fuel"]), l.db.tuning.xp_per_fuel);
    for faction in Faction::all() {
        let other = if faction == Faction::Soviet {
            Faction::Wehrmacht
        } else {
            Faction::Soviet
        };
        let (_, mut w) = live_pair(faction, other).unwrap();
        let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        assert!(
            !w.squads[&id].vet_ranks.is_empty(),
            "{faction:?}: live veterancy ranks"
        );
        let p = w.squad_vet_progress(id).unwrap();
        let rank1 = w.squads[&id]
            .vet_ranks
            .iter()
            .find(|r| r.rank == 1)
            .unwrap()
            .xp_required;
        assert_eq!(p.tier_end_xp, rank1, "{faction:?}");
        w.award_squad_vet_xp(id, rank1);
        let p = w.squad_vet_progress(id).unwrap();
        assert_eq!(p.vet_level, 1, "{faction:?} reaches vet 1 at {rank1}");
        assert!(p.fraction_0_to_1.abs() < 1e-3);
    }
}

// =======================================================================================
// BUG-102: base income without the HQ
// =======================================================================================

#[test]
fn losing_the_hq_does_not_stop_base_manpower() {
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    let team = w.players[0].team;
    let before = w.income_per_min(team);
    let hq_b = w
        .buildings
        .iter()
        .find(|b| b.owner == 0 && b.kind == BuildingKind::Hq)
        .unwrap()
        .clone();
    let hq = hq_b.id;
    // A barracks still stands, so losing the HQ is not annihilation.
    let barracks_id = w.next_building_id;
    w.next_building_id += 1;
    w.buildings.push(PlacedBuilding {
        id: barracks_id,
        kind: BuildingKind::Barracks,
        x: hq_b.x,
        z: hq_b.z + 25.0,
        ..hq_b
    });
    w.apply_building_damage(&[(hq, 1.0e7)]);
    assert!(
        w.buildings.iter().all(|b| b.id != hq || b.hp <= 0.0),
        "HQ destroyed"
    );
    assert_eq!(w.winner_team, None, "the match goes on");
    let after = w.income_per_min(team);
    assert_eq!(before.0, after.0, "base manpower rate unchanged");
    assert!(after.0 >= 100.0);
    let mp0 = w.players[0].resources.manpower;
    steps(&mut w, secs(30.0));
    let gained = w.players[0].resources.manpower - mp0;
    assert!(
        gained >= after.0 * 0.5 * 0.9,
        "30 s of income still arrives ({gained})"
    );
}

// =======================================================================================
// BUG-103: explosive friendly fire
// =======================================================================================

fn friendly_blast_loss(name: &str, payload: GrenadePayload) -> f32 {
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    let own = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, own, 0.0, 0.0);
    let hp0: f32 = w.squads[&own].model_hps.iter().sum();
    w.grenades.push(ActiveGrenade {
        id: 77_777,
        owner_team: 0,
        start_x: 0.0,
        start_z: 0.0,
        target_x: 0.0,
        target_z: 0.0,
        fuse_total: SIM_DT,
        fuse_remaining: SIM_DT * 0.5,
        payload,
        source_player: 0,
        source_name: name.into(),
        source_role: SquadRole::Pioneer,
        source_mortar: false,
        source_squad: None,
    });
    w.step();
    let hp1: f32 = w
        .squads
        .get(&own)
        .map_or(0.0, |s| s.model_hps.iter().take(s.models as usize).sum());
    hp0 - hp1
}

#[test]
fn a_demolition_charge_hurts_its_own_side_in_full() {
    assert_eq!(
        banded_friendly_fire_override("Demolition Charge"),
        Some(FriendlyFireBands::flat(1.0))
    );
    assert_eq!(
        banded_friendly_fire_override("Satchel Charge"),
        None,
        "the role rule keeps 0.25"
    );
    let demo = friendly_blast_loss("Demolition Charge", GrenadePayload::SatchelCharge);
    let satchel = friendly_blast_loss("Satchel Charge", GrenadePayload::SatchelCharge);
    assert!(satchel > 0.0, "the satchel nicks its own side");
    let full: f32 = {
        let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
        let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        w.squads[&id].model_hps.iter().sum()
    };
    assert!(
        demo > satchel,
        "the demolition charge hits harder ({demo} vs {satchel})"
    );
    assert!(
        demo >= full * 0.999,
        "and wipes the squad at its feet ({demo} of {full})"
    );
}

#[test]
fn a_planted_demolition_charge_deals_its_full_blast_to_friends() {
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    let own = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, own, 0.0, 0.0);
    let models0 = w.squads[&own].models;
    w.demo_charges.push(DemoCharge {
        id: 1,
        owner: 0,
        team: 0,
        x: 0.0,
        z: 0.0,
        fuse_secs: SIM_DT * 0.5,
        damage: 250.0,
        radius: 6.0,
        planted_by: own,
        player_triggered: false,
        arm_secs: 0.0,
        detonating: false,
    });
    steps(&mut w, 2);
    let left = w.squads.get(&own).map_or(0, |s| s.models);
    assert!(
        left < models0,
        "a 250-damage charge at its feet kills ({models0} -> {left})"
    );
}

#[test]
fn live_friendly_fire_bands_match_the_archive() {
    let Some(l) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let mut bad = Vec::new();
    let bands = |stem: &str| {
        let w = l.rgd(
            l.weapons
                .get(stem)
                .unwrap_or_else(|| panic!("{stem}: no weapon")),
        );
        let ae = w
            .root
            .get_path(&["weapon_bag", "area_effect"])
            .and_then(RgdValue::as_table)
            .cloned()
            .expect("area_effect");
        FriendlyFireBands {
            near: f(&ae, &["damage_friendly", "near"]),
            mid: f(&ae, &["damage_friendly", "mid"]),
            far: f(&ae, &["damage_friendly", "far"]),
        }
    };
    for (_, stem, want) in RETAIL_FRIENDLY_FIRE {
        let got = bands(stem);
        if !(close(got.near, want.near) && close(got.mid, want.mid) && close(got.far, want.far)) {
            bad.push(format!("{stem}: {got:?} vs {want:?}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    // The archive's demolition charge authors 0.25; JD's M55 rule deals it in full.
    let demo = bands("engineer_demoliion_mp");
    assert!(close(demo.near, 0.25) && close(demo.far, 0.25), "{demo:?}");
    assert_eq!(DEMOLITION_FRIENDLY_FIRE, FriendlyFireBands::flat(1.0));
}

// =======================================================================================
// BUG-104: the one-way border
// =======================================================================================

#[test]
fn units_never_walk_off_the_map() {
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    let (hw, _) = w.playable_half_extents();
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, id, hw - 1.0, 0.0);
    {
        let sq = w.squads.get_mut(&id).unwrap();
        sq.waypoints = vec![(hw + 30.0, 0.0)];
        sq.target_pos = Some((hw + 30.0, 0.0));
    }
    let mut max_x = f32::MIN;
    for _ in 0..secs(10.0) {
        w.step();
        max_x = max_x.max(w.squads[&id].x);
    }
    assert!(max_x <= hw + 1e-3, "stayed inside ({max_x} vs {hw})");
}

#[test]
fn a_unit_outside_may_only_come_in() {
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    let (hw, _) = w.playable_half_extents();
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, id, hw + 8.0, 0.0);
    {
        let sq = w.squads.get_mut(&id).unwrap();
        sq.waypoints = vec![(hw + 40.0, 0.0)];
        sq.target_pos = Some((hw + 40.0, 0.0));
    }
    for _ in 0..secs(4.0) {
        let x0 = w.squads[&id].x;
        w.step();
        assert!(w.squads[&id].x <= x0 + 1e-4, "never further out");
    }
    {
        let sq = w.squads.get_mut(&id).unwrap();
        sq.waypoints = vec![(hw - 20.0, 0.0)];
        sq.target_pos = Some((hw - 20.0, 0.0));
    }
    steps(&mut w, secs(10.0));
    let x = w.squads[&id].x;
    assert!(x < hw, "walked in ({x})");
    {
        let sq = w.squads.get_mut(&id).unwrap();
        sq.waypoints = vec![(hw + 40.0, 0.0)];
        sq.target_pos = Some((hw + 40.0, 0.0));
    }
    steps(&mut w, secs(6.0));
    assert!(w.squads[&id].x <= hw + 1e-3, "and stays in");
}

// =======================================================================================
// BUG-105: vaulting
// =======================================================================================

fn crossing_run(auto: bool) -> (bool, Vec<f32>, (f32, f32)) {
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    w.field_defenses.push(sandbag(500, 0, 0.0, 0.0, 0.0));
    if auto {
        w.apply_commands(0, &[SimCommand::SetAutoVault { enabled: true }]);
    }
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, id, 0.0, -8.0);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: id,
            x: 0.0,
            z: 10.0,
            facing: None,
        }],
    );
    let mut vaulted = false;
    let mut crossings = Vec::new();
    let mut prev_z = w.squads[&id].z;
    for _ in 0..secs(25.0) {
        w.step();
        vaulted |= w.is_vaulting(id);
        let sq = &w.squads[&id];
        if prev_z < 0.0 && sq.z >= 0.0 {
            crossings.push(sq.x);
        }
        prev_z = sq.z;
    }
    let sq = &w.squads[&id];
    (vaulted, crossings, (sq.x, sq.z))
}

#[test]
fn auto_vault_off_walks_round_the_sandbags() {
    let (vaulted, crossings, end) = crossing_run(false);
    assert!(!vaulted, "no vault with auto-vault off");
    assert!(!crossings.is_empty(), "got to the far side");
    let half_len = {
        let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
        w.field_defenses.push(sandbag(500, 0, 0.0, 0.0, 0.0));
        w.sandbag_half_len(500)
    };
    assert!(
        crossings.iter().all(|x| x.abs() > half_len),
        "went round the end: {crossings:?}"
    );
    assert!(
        dist_sq(end.0, end.1, 0.0, 10.0) < 3.0 * 3.0,
        "arrived ({end:?})"
    );
}

#[test]
fn auto_vault_on_hops_the_sandbags_and_carries_on() {
    let (vaulted, crossings, end) = crossing_run(true);
    assert!(vaulted, "vaulted");
    assert!(
        crossings.iter().any(|x| x.abs() < 1.5),
        "straight over: {crossings:?}"
    );
    assert!(
        dist_sq(end.0, end.1, 0.0, 10.0) < 3.0 * 3.0,
        "arrived ({end:?})"
    );
}

#[test]
fn auto_vault_is_off_by_default_per_player_and_in_the_hash() {
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    assert!(!w.auto_vault(0) && !w.auto_vault(1));
    let h0 = w.state_hash();
    w.apply_commands(0, &[SimCommand::SetAutoVault { enabled: true }]);
    assert!(w.auto_vault(0) && !w.auto_vault(1));
    assert_ne!(w.state_hash(), h0);
    w.apply_commands(0, &[SimCommand::SetAutoVault { enabled: false }]);
    assert!(!w.auto_vault(0));
    assert_eq!(w.state_hash(), h0);
    // Old snapshots without the field read back as off.
    let st: M55State = serde_json::from_str("{}").unwrap();
    assert!(st.auto_vault.is_empty());
}

#[test]
fn an_explicit_vault_order_goes_over_man_by_man() {
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    w.field_defenses.push(sandbag(501, 0, 0.0, 0.0, 0.0));
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, id, 0.5, -6.0);
    w.apply_commands(
        0,
        &[SimCommand::VaultBarrier {
            squad_ids: vec![id],
            x: 0.0,
            z: 0.0,
        }],
    );
    // Milestone 85 (BUG-561): each man climbs the bags when he comes to them.
    let mut saw = None;
    let mut climbed = std::collections::BTreeMap::new();
    let mut crossed = std::collections::BTreeMap::new();
    for t in 0..secs(15.0) {
        w.step();
        for (i, (mx, mz)) in SimWorld::model_positions(&w.squads[&id]).into_iter().enumerate() {
            if mz > 0.0 {
                crossed.entry(i).or_insert(mx);
            }
        }
        saw = saw.or(w.squad_vault_state(id));
        let sq = &w.squads[&id];
        for i in 0..sq.models as usize {
            let up = w.model_vault_progress(id, i).unwrap_or(0.0);
            if up > 0.0 && up < 1.0 {
                climbed.entry(i).or_insert(t);
                let z = sq.z + sq.slot_offsets[i].1;
                assert!(z.abs() < 1.5, "man {i} climbs nothing at {z:.1}");
            }
        }
    }
    let v = saw.expect("vaulted");
    assert!(v.from.1 < 0.0 && v.to.1 > 0.0, "{v:?}");
    // The outer men of the loose line come past the ends of the 6 m wall.
    let half_len = w.sandbag_half_len(501);
    assert_eq!(crossed.len(), w.squads[&id].models as usize, "{crossed:?}");
    for (i, x) in &crossed {
        assert_eq!(
            climbed.contains_key(i),
            x.abs() <= half_len,
            "man {i} crossed at {x:.1}: {climbed:?}"
        );
    }
    assert!(climbed.len() >= 4, "{climbed:?}");
    let when: std::collections::BTreeSet<_> = climbed.values().collect();
    assert!(when.len() >= 3, "not all at once: {climbed:?}");
    assert!(w.squads[&id].z > 0.0, "landed on the far side");
    assert!(!w.is_vaulting(id));
    assert_eq!(
        SimCommand::VaultBarrier {
            squad_ids: vec![id],
            x: 0.0,
            z: 0.0
        }
        .squad_id(),
        None
    );
}

// =======================================================================================
// BUG-106: attacking neutral buildables
// =======================================================================================

#[test]
fn neutral_sandbags_are_ignored_until_ordered_then_shot_apart() {
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    // A neutral-style sandbag wall of the enemy side, 20 m away.
    w.field_defenses.push(sandbag(600, 1, 0.0, 20.0, 0.0));
    let id = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    put(&mut w, id, 0.0, 0.0);
    steps(&mut w, secs(15.0));
    let hp = |w: &SimWorld| {
        w.field_defenses
            .iter()
            .find(|d| d.id == 600)
            .map_or(0.0, |d| d.hp)
    };
    assert_eq!(
        hp(&w),
        FieldDefenseKind::Sandbags.max_hp(),
        "auto-acquire leaves neutral cover alone (M47)"
    );
    assert!(w.field_defense_attackable_by(0, 600));
    w.apply_commands(
        0,
        &[SimCommand::AttackFieldDefense {
            squad_ids: vec![id],
            defense_id: 600,
        }],
    );
    assert_eq!(w.squad_field_defense_target(id), Some(600));
    let mut destroyed = false;
    for _ in 0..secs(90.0) {
        w.step();
        if w.field_defenses.iter().any(|d| d.id == 600 && d.destroyed)
            || !w.field_defenses.iter().any(|d| d.id == 600)
        {
            destroyed = true;
            break;
        }
    }
    assert!(destroyed, "shot apart (hp left {})", hp(&w));
    assert_eq!(w.squad_field_defense_target(id), None);
    // A move order cancels the attack.
    w.field_defenses.push(sandbag(601, 1, 0.0, 20.0, 0.0));
    w.apply_commands(
        0,
        &[SimCommand::AttackFieldDefense {
            squad_ids: vec![id],
            defense_id: 601,
        }],
    );
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: id,
            x: -10.0,
            z: 0.0,
            facing: None,
        }],
    );
    assert_eq!(w.squad_field_defense_target(id), None);
}

#[test]
fn a_far_defense_is_walked_up_to() {
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    w.field_defenses.push(sandbag(700, 1, 0.0, 70.0, 0.0));
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, id, 0.0, 0.0);
    // A spotter near it so it is in sight.
    let eye = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, eye, 5.0, 60.0);
    assert!(w.order_attack_field_defense(0, id, 700));
    steps(&mut w, secs(20.0));
    let d = w.squads[&id].z;
    assert!(d > 20.0, "walked toward it ({d})");
    // Mines and own non-neutral defenses are never attack targets.
    let mut mine = sandbag(701, 1, 0.0, 60.0, 0.0);
    mine.kind = FieldDefenseKind::LandMine;
    w.field_defenses.push(mine);
    assert!(!w.field_defense_attackable_by(0, 701));
}

#[test]
fn live_buildable_hitpoints_match_the_archive() {
    let Some(l) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    for (ebp, kind) in [
        ("truppen_sandbag_fence", FieldDefenseKind::Sandbags),
        ("brit_sandbag_fence", FieldDefenseKind::Sandbags),
        ("barbed_wire_fence_mp", FieldDefenseKind::BarbedWire),
        ("barbed_wire_fence_volk_mp", FieldDefenseKind::BarbedWire),
        ("tank_trap", FieldDefenseKind::TankTrap),
        ("aef_tank_trap_mp", FieldDefenseKind::TankTrap),
    ] {
        let e = l.rgd(l.ebps.get(ebp).unwrap_or_else(|| panic!("{ebp}")));
        let hp = find_value(&e.root, "hitpoints")
            .and_then(RgdValue::as_f32)
            .expect("hitpoints");
        assert_eq!(hp, kind.max_hp(), "{ebp}");
    }
}

// =======================================================================================
// BUG-108: minimum range
// =======================================================================================

#[test]
fn barrages_inside_their_minimum_range_are_refused() {
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    let mortar = w.spawn_squad(0, SquadRole::Mortar).unwrap();
    put(&mut w, mortar, -40.0, 0.0);
    let (min, max) = w
        .unit_barrage_range_bounds(mortar, None)
        .expect("a mortar barrage");
    assert!(min >= 25.0 - 1e-3 && max > min, "({min}, {max})");
    w.apply_commands(
        0,
        &[SimCommand::Barrage {
            squad_id: mortar,
            x: -30.0,
            z: 0.0,
        }],
    );
    assert!(w.squads[&mortar].pending_barrage.is_none(), "10 m: refused");
    assert!(w.tickers.iter().any(|t| t.text.contains("MINIMUM RANGE")));
    w.apply_commands(
        0,
        &[SimCommand::Barrage {
            squad_id: mortar,
            x: 0.0,
            z: 0.0,
        }],
    );
    assert!(
        w.squads[&mortar].pending_barrage.is_some(),
        "40 m: accepted"
    );

    let kat = w.spawn_squad(0, SquadRole::RocketArtillery).unwrap();
    put(&mut w, kat, -60.0, 30.0);
    let (min, _) = w.unit_barrage_range_bounds(kat, None).expect("rockets");
    assert!(min >= 50.0 - 1e-3, "BM-13 min {min}");
    w.apply_commands(
        0,
        &[SimCommand::Barrage {
            squad_id: kat,
            x: -30.0,
            z: 30.0,
        }],
    );
    assert!(w.squads[&kat].pending_barrage.is_none(), "30 m: refused");
}

#[test]
fn rifle_grenades_refuse_point_blank() {
    let mut w = offline_world(Faction::Wehrmacht, Faction::Soviet);
    w.players[0].faction_techs.insert(FactionTech::BattlePhase1);
    let gren = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, gren, 0.0, 0.0);
    let mun0 = w.players[0].resources.munitions;
    w.apply_commands(
        0,
        &[SimCommand::ThrowGrenade {
            squad_id: gren,
            x: 8.0,
            z: 0.0,
        }],
    );
    assert_eq!(
        w.players[0].resources.munitions, mun0,
        "8 m: refused, unpaid"
    );
    assert!(w.squads[&gren].pending_throw.is_none());
    w.apply_commands(
        0,
        &[SimCommand::ThrowGrenade {
            squad_id: gren,
            x: 18.0,
            z: 0.0,
        }],
    );
    assert!(w.squads[&gren].pending_throw.is_some(), "18 m: fired");
    assert_eq!(legacy_rifle_grenade_min_range("Rifle Grenade"), 15.0);
    assert_eq!(legacy_rifle_grenade_min_range("M9 Rifle Grenade"), 20.0);
}

#[test]
fn live_kit_barrage_minimum_ranges_come_from_the_archive() {
    let Some((l, mut w)) = live_pair(Faction::Soviet, Faction::Wehrmacht) else {
        return;
    };
    for (sbps, role, weapon) in [
        (
            "katyusha_bm-13n_squad_mp",
            SquadRole::RocketArtillery,
            "katyusha_bm_13_16_rocket_mp",
        ),
        (
            "m1937_152mm_ml_20_artillery_mp",
            SquadRole::AtGun,
            "152mm_m-30_mp",
        ),
        (
            "pm-82_41_mortar_squad_mp",
            SquadRole::Mortar,
            "pm-41_82mm_mortar_barrage_mp",
        ),
        (
            "m1942_zis-3_76mm_at_gun_squad_mp",
            SquadRole::AtGun,
            "zis_3_76mm_he_barrage_mp",
        ),
    ] {
        let id = w.spawn_squad(0, role).unwrap();
        w.squads.get_mut(&id).unwrap().retail_squad = sbps.into();
        put(&mut w, id, -60.0, 0.0);
        let (min, max) = w
            .unit_barrage_range_bounds(id, None)
            .unwrap_or_else(|| panic!("{sbps}: bounds"));
        assert!(max > min, "{sbps}: ({min}, {max})");
        if let Some(path) = l.weapons.get(weapon) {
            let wr = l.rgd(path);
            let archive_min = f(&wr.root, &["weapon_bag", "range", "min"]);
            assert_eq!(min, archive_min, "{sbps}: kit min vs {weapon}");
        }
        // Refused inside, ticker shown.
        let n = w.tickers.len();
        w.apply_commands(
            0,
            &[SimCommand::Barrage {
                squad_id: id,
                x: -60.0 + min * 0.5,
                z: 0.0,
            }],
        );
        assert!(
            w.squads[&id].pending_barrage.is_none(),
            "{sbps}: refused at {}",
            min * 0.5
        );
        assert!(w.tickers.len() > n, "{sbps}: ticker");
        w.squads.remove(&id);
    }
}
