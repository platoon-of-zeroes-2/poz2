//! Playtest reports of v0.86.0 against retail: snares on every kind of vehicle (BUG-671 to
//! 673), the Oberkommando's wire (BUG-675), houses that stop shells (BUG-676), garrisons
//! that take their orders (BUG-678) and the base's Flak 38 (BUG-679).
use poz2_map::portable_math::PortableMath;
use super::vehicles::bulletins_and_crush_tests::built;
use super::commanders::commander_cards_tests::{each, run};
use super::abilities::execution_audit_tests::{army_of, grant, put, raise, range_world, spawn};
use super::*;
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use crate::squad_kits::{AbilityArchetype, AbilityTargetMode, RetailAbilitySpec};
use poz2_map::CrushTier;

// ---- snares ---------------------------------------------------------------------------------

/// The snares of the five armies: who throws, and what.
const SNARES: [(&str, &str); 11] = [
    ("volksgrenadier_squad_mp", "volksgrenadier_panzerfaust_mp"),
    ("panzerfusilier_squad_mp", "panzerfusilier_at_rifle_grenade"),
    ("grenadier_squad_mp", "grenadier_panzerfaust_mp"),
    ("ostruppen_squad_mp", "osttruppen_panzerfaust_mp"),
    ("conscript_squad_mp", "anti_tank_grenade_mp"),
    ("partisans_squad_mp", "anti_tank_grenade_partisan_mp"),
    ("riflemen_squad_mp", "rifleman_at_rifle_grenade_vet"),
    ("tommy_squad_tank_hunter_mp", "tommy_heat_grenade_mp"),
    ("sapper_squad_mp", "sapper_heat_grenade_mp"),
    // No engine breaker, but the only thing Penals have against a hull (BUG-684).
    (
        "penal_battalion_mp",
        "satchel_charge_throw_ability_homing_mp",
    ),
    (
        "riflemen_cavalry_squad_mp",
        "cavalry_at_satchel_charge_homing_mp",
    ),
];

const ALLIED_VEHICLES: [&str; 9] = [
    "m3a1_scout_car_squad_mp",
    "t-70m_mp",
    "m20_utility_car_squad_mp",
    "su-76m_mp",
    "m10_tank_destroyer_squad_mp",
    "t_34_76_squad_mp",
    "m4a3_sherman_squad_mp",
    "is-2_mp",
    "churchill_default_squad_mp",
];

const AXIS_VEHICLES: [&str; 9] = [
    "kubelwagen_squad_mp",
    "scoutcar_sdkfz222_mp",
    "sdkfz_251_halftrack_squad_mp",
    "stug_iii_squad_mp",
    "ostwind_squad_mp",
    "panzer_iv_squad_mp",
    "panther_squad_mp",
    "tiger_squad_mp",
    "elefant_tank_destroyer_squad_mp",
];

fn spec(w: &SimWorld, id: SquadId, stem: &str) -> Option<RetailAbilitySpec> {
    let kit = w.squad_kit(&w.squads[&id])?;
    kit.abilities.iter().find(|a| a.stem == stem).cloned()
}

fn throw(w: &mut SimWorld, id: SquadId, stem: &str, at: (f32, f32), unit: Option<SquadId>) {
    w.apply_commands(
        0,
        &[SimCommand::ActivateSquadAbility {
            squad_id: id,
            ability_stem: stem.into(),
            target_x: at.0,
            target_z: at.1,
            target_squad: unit,
            end_x: None,
            end_z: None,
        }],
    );
}

/// Whether the snare of `id` left the thrower's hands within `secs`.
fn thrown(w: &mut SimWorld, id: SquadId, secs: f32) -> bool {
    (0..(secs * SIM_TICK_HZ as f32) as u32).any(|_| {
        w.step();
        let up = |s: &Squad| s.pending_snare.is_some() || s.pending_throw.is_some();
        w.squads.get(&id).is_some_and(up)
    })
}

/// A thrower at the origin and a vehicle that neither shoots nor crushes `z` metres north.
fn snare_world(l: &Live, stem: &str, target: &str, z: f32, yaw: f32) -> (SimWorld, [SquadId; 2]) {
    let mut w = range_world(&l.db, army_of(&l.db, stem), 7);
    let id = spawn(&mut w, l, 0, stem, 0.0, 0.0, 0.0).expect(stem);
    let foe = spawn(&mut w, l, 1, target, 0.0, z, yaw).expect(target);
    w.squads.get_mut(&foe).unwrap().hold_fire = true;
    let sq = w.squads.get_mut(&id).unwrap();
    sq.vet_level = 3;
    // Only the snare may hurt the target.
    sq.hold_fire = true;
    w.players[0].unlocked_at_grenade = true;
    // Whatever the snares of the squad ask for: researches, buildings, a fitted package.
    let gates: Vec<String> = w
        .squad_kit(&w.squads[&id])
        .into_iter()
        .flat_map(|k| &k.abilities)
        .filter(|a| SNARES.iter().any(|s| s.1 == a.stem))
        .flat_map(|a| a.gates.iter().chain(&a.display_gates).cloned())
        .collect();
    grant(&mut w, id, &gates);
    w.step();
    (w, [id, foe])
}

#[test]
fn live_every_snare_takes_every_kind_of_vehicle() {
    let Some(l) = live() else { return };
    let cases: Vec<(&str, &str, &str)> = SNARES
        .iter()
        .flat_map(|&(who, what)| {
            let axis = matches!(army_of(&l.db, who), Faction::Wehrmacht | Faction::Okw);
            let foes = if axis { ALLIED_VEHICLES } else { AXIS_VEHICLES };
            foes.map(|foe| (who, what, foe))
        })
        .collect();
    let faults: Vec<String> = each(&cases, |&(who, what, foe)| {
        let (mut w, [id, mark]) = snare_world(&l, who, foe, 11.0, 0.0);
        let Some(a) = spec(&w, id, what) else {
            return Some(format!("{who} has no {what}"));
        };
        let satchel = a.archetype == AbilityArchetype::Satchel;
        if a.archetype != AbilityArchetype::AtGrenade && !satchel
            || a.target_mode != AbilityTargetMode::EnemyVehicle
        {
            return Some(format!(
                "{what} is {:?} at {:?}",
                a.archetype, a.target_mode
            ));
        }
        if let Some(lock) = w.ability_lock(&w.squads[&id], &a) {
            return Some(format!("{who} {what} locked: {lock:?}"));
        }
        let hp = w.squads[&mark].total_hp();
        throw(&mut w, id, what, (0.0, 11.0), Some(mark));
        if !thrown(&mut w, id, 6.0) {
            return Some(format!("{who} {what} never thrown at {foe}"));
        }
        run(&mut w, 6.0);
        // From behind, every one of them goes through but for the heaviest tanks.
        let hurt = w.squads.get(&mark).map_or(hp, |s| hp - s.total_hp());
        let heavy = ["is-2", "churchill", "tiger", "elefant"];
        (hurt < 1.0 && !heavy.iter().any(|h| foe.starts_with(h)))
            .then(|| format!("{who} {what} did nothing to {foe}"))
    })
    .into_iter()
    .flatten()
    .collect();
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// JD's case: the Volksgrenadiers run after an SU-76M that drives off, and throw.
#[test]
fn volksgrenadiers_follow_a_driving_su_76_and_snare_it() {
    let Some(l) = live() else { return };
    let faust = "volksgrenadier_panzerfaust_mp";
    let (mut w, [id, foe]) = snare_world(&l, "volksgrenadier_squad_mp", "su-76m_mp", 20.0, 0.0);
    w.apply_commands(
        1,
        &[SimCommand::Move {
            squad_id: foe,
            x: 0.0,
            z: 45.0,
            facing: None,
        }],
    );
    throw(&mut w, id, faust, (0.0, 20.0), Some(foe));
    assert!(thrown(&mut w, id, 25.0), "they lost it");
}

/// BUG-684: the Anti-Vehicle Satchel lies on the vehicle until it goes off.
#[test]
fn a_penal_satchel_rides_along_on_the_vehicle_it_was_tossed_onto() {
    let Some(l) = live() else { return };
    let what = "satchel_charge_throw_ability_homing_mp";
    let (mut w, [id, foe]) = snare_world(&l, "penal_battalion_mp", "panzer_iv_squad_mp", 8.0, 0.0);
    let hp = w.squads[&foe].total_hp();
    throw(&mut w, id, what, (0.0, 8.0), Some(foe));
    assert!(thrown(&mut w, id, 2.0));
    w.apply_commands(
        1,
        &[SimCommand::Move {
            squad_id: foe,
            x: 0.0,
            z: 60.0,
            facing: None,
        }],
    );
    run(&mut w, 7.0);
    let tank = &w.squads[&foe];
    assert!(tank.z > 20.0, "it drove off to {}", tank.z);
    assert!(hp - tank.total_hp() > 300.0, "with the charge on its deck");
}

#[test]
fn a_snare_clicked_beside_the_hull_takes_the_vehicle() {
    let Some(l) = live() else { return };
    let faust = "volksgrenadier_panzerfaust_mp";
    let (mut w, [id, _]) = snare_world(&l, "volksgrenadier_squad_mp", "su-76m_mp", 12.0, 0.0);
    throw(&mut w, id, faust, (3.0, 13.0), None);
    assert!(thrown(&mut w, id, 6.0));
}

#[test]
fn a_volksgrenadier_panzerfaust_waits_for_a_headquarters() {
    let Some(l) = live() else { return };
    let faust = "volksgrenadier_panzerfaust_mp";
    let mut w = range_world(&l.db, Faction::Okw, 1);
    let id = spawn(&mut w, &l, 0, "volksgrenadier_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let a = spec(&w, id, faust).unwrap();
    assert_eq!(
        w.ability_lock(&w.squads[&id], &a),
        Some(crate::abilities::squad_kit_card::AbilityLockReason::Tech)
    );
    raise(&mut w, BuildingKind::SupportDepot);
    assert_eq!(w.ability_lock(&w.squads[&id], &a), None);
}

// ---- wire -----------------------------------------------------------------------------------

fn wire(faction: Faction, hp: f32) -> FieldDefense {
    let mut d = built(8100, faction, FieldDefenseKind::BarbedWire, 0.0, 0.0);
    (d.hp, d.max_hp) = (hp, hp);
    d
}

#[test]
fn live_the_two_okw_fences_match_the_archive() {
    let Some(l) = live() else { return };
    use super::commanders::commander_cards_tests::num;
    let hp = |stem: &str| num(&l.rgd(&l.ebps[stem]).root, &["health_ext", "hitpoints"]);
    let heavy = wire(Faction::Okw, hp("reinforced_barbed_wire_fence_mp"));
    let razor = wire(Faction::Okw, hp("barbed_wire_fence_volk_mp"));
    assert_eq!((heavy.max_hp, razor.max_hp), (200.0, 110.0));
    assert!(heavy.is_reinforced_wire() && !razor.is_reinforced_wire());
    let light = |stem: &str| {
        let t = l.rgd(&l.ebps[stem]).root;
        let v = t.get_path(&["impass_ext", "light_crush"]).cloned();
        matches!(v, Some(poz2_rgd::RgdValue::Bool(true)))
    };
    assert!(
        light("reinforced_barbed_wire_fence_mp"),
        "stops light vehicles"
    );
    assert!(!light("barbed_wire_fence_volk_mp"));
    assert_ne!(heavy.crush_tier(), Some(CrushTier::Light));
    assert_eq!(razor.crush_tier(), Some(CrushTier::Light));
}

#[test]
fn a_light_tank_flattens_razor_wire_but_not_the_reinforced_fence() {
    let Some(l) = live() else { return };
    let stands_after = |hp: f32, tank: &str| {
        let mut w = range_world(&l.db, Faction::Soviet, 1);
        w.field_defenses.push(wire(Faction::Okw, hp));
        let id = spawn(&mut w, &l, 0, tank, 0.0, -14.0, 0.0).unwrap();
        w.squads.get_mut(&id).unwrap().hold_fire = true;
        w.apply_commands(
            0,
            &[SimCommand::Move {
                squad_id: id,
                x: 0.0,
                z: 16.0,
                facing: None,
            }],
        );
        run(&mut w, 14.0);
        !w.field_defenses.iter().any(|d| d.id == 8100 && d.destroyed)
            && w.field_defenses.iter().any(|d| d.id == 8100)
    };
    assert!(!stands_after(110.0, "t-70m_mp"), "razor wire under a T-70");
    assert!(
        stands_after(200.0, "t-70m_mp"),
        "the reinforced fence holds"
    );
    assert!(!stands_after(200.0, "t_34_76_squad_mp"), "but not a T-34");
}

#[test]
fn a_tank_parked_beside_wire_leaves_it_alone() {
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::Soviet, 1);
    w.field_defenses.push(wire(Faction::Okw, 110.0));
    let id = spawn(&mut w, &l, 0, "t-70m_mp", 0.0, 3.6, 0.0).unwrap();
    w.squads.get_mut(&id).unwrap().hold_fire = true;
    run(&mut w, 5.0);
    assert!(
        w.field_defenses
            .iter()
            .any(|d| d.id == 8100 && !d.destroyed)
    );
}

// ---- houses -------------------------------------------------------------------------------

const HOUSE: u32 = 9100;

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
        half_w: 6.0,
        half_d: 4.0,
        ..Default::default()
    }
}

/// What `gun` does in 20 s to a tank (or a garrison) behind or in a house: damage to the
/// target, damage to the house.
fn through(l: &Live, gun: &str, foe: &str, house_at: (f32, f32), inside: bool) -> (f32, f32) {
    let mut w = range_world(&l.db, army_of(&l.db, gun), 11);
    w.world_buildings.push(house(house_at.0, house_at.1));
    let id = spawn(&mut w, l, 0, gun, 0.0, 0.0, 0.0).expect(gun);
    let mark = spawn(&mut w, l, 1, foe, 0.0, 34.0, 0.0).expect(foe);
    if inside {
        assert!(w.enter_garrison(mark, HOUSE));
    }
    let sq = w.squads.get_mut(&mark).unwrap();
    sq.hold_fire = true;
    let hp = sq.total_hp();
    // A comrade past the house sees what the gun cannot.
    let eyes = spawn(&mut w, l, 0, gun, 25.0, 30.0, 0.0).unwrap();
    w.squads.get_mut(&eyes).unwrap().hold_fire = true;
    w.apply_commands(
        0,
        &[SimCommand::AttackSquad {
            squad_id: id,
            target_id: mark,
        }],
    );
    for _ in 0..20 * SIM_TICK_HZ {
        let sq = w.squads.get_mut(&id).unwrap();
        (sq.x, sq.z) = (0.0, 0.0);
        w.step();
        if !w.squads.contains_key(&mark) {
            break;
        }
    }
    let left = w.squads.get(&mark).map_or(0.0, |s| s.total_hp());
    let wall = w.world_buildings.iter().find(|b| b.id == HOUSE);
    (hp - left, 5000.0 - wall.map_or(0.0, |b| b.hp))
}

#[test]
fn a_house_stops_the_shells_of_guns_and_tanks() {
    let Some(l) = live() else { return };
    for (gun, foe) in [
        ("m1942_zis-3_76mm_at_gun_squad_mp", "panzer_iv_squad_mp"),
        ("pak40_75mm_at_gun_squad_mp", "t_34_76_squad_mp"),
        ("t_34_76_squad_mp", "panzer_iv_squad_mp"),
    ] {
        let (tank, wall) = through(&l, gun, foe, (0.0, 17.0), false);
        assert_eq!(tank, 0.0, "{gun} shot through a house");
        assert!(wall > 0.0, "{gun}: the wall takes the shell");
        let (tank, _) = through(&l, gun, foe, (40.0, 17.0), false);
        assert!(tank > 0.0, "{gun} with a clear field of fire");
    }
}

#[test]
fn a_pak_43_shoots_through_houses() {
    let Some(l) = live() else { return };
    let gun = "pak43_88mm_at_gun_squad_mp";
    let (tank, _) = through(&l, gun, "t_34_76_squad_mp", (0.0, 17.0), false);
    assert!(tank > 0.0, "retail `ignore_shot_blocking`");
}

#[test]
fn a_garrison_is_no_safer_for_the_house_it_sits_in() {
    let Some(l) = live() else { return };
    let gun = "t_34_76_squad_mp";
    let (_, wall) = through(&l, gun, "grenadier_squad_mp", (0.0, 34.0), true);
    assert!(
        wall > 0.0,
        "the gun fires at the house it is ordered to clear"
    );
}

// ---- garrisons ------------------------------------------------------------------------------

#[test]
fn a_garrison_stays_in_and_shoots_whom_it_is_told_to() {
    let Some(l) = live() else { return };
    for stem in ["mg42_heavy_machine_gun_squad_mp", "grenadier_squad_mp"] {
        let mut w = range_world(&l.db, Faction::Wehrmacht, 3);
        w.world_buildings.push(house(0.0, 0.0));
        let id = spawn(&mut w, &l, 0, stem, 0.0, -8.0, 0.0).unwrap();
        assert!(w.enter_garrison(id, HOUSE));
        let near = spawn(&mut w, &l, 1, "conscript_squad_mp", 0.0, 14.0, 0.0).unwrap();
        let far = spawn(&mut w, &l, 1, "conscript_squad_mp", -4.0, -27.0, 0.0).unwrap();
        for foe in [near, far] {
            let sq = w.squads.get_mut(&foe).unwrap();
            sq.hold_fire = true;
            sq.hp_per_model = 1.0e5;
            sq.model_hps.fill(1.0e5);
        }
        run(&mut w, 6.0);
        w.apply_commands(
            0,
            &[SimCommand::AttackSquad {
                squad_id: id,
                target_id: far,
            }],
        );
        // An MG carries its gun to the other window first.
        run(&mut w, 6.0);
        let before = [near, far].map(|f| w.squads[&f].total_hp());
        run(&mut w, 12.0);
        let hurt = [near, far].map(|f| w.squads[&f].total_hp());
        assert_eq!(w.squads[&id].garrisoned_in, Some(HOUSE), "{stem} stays in");
        assert!(hurt[1] < before[1], "{stem} shoots the squad it was given");
        assert!(
            before[1] - hurt[1] > before[0] - hurt[0],
            "{stem} spends its fire on the nearer squad"
        );
    }
}

// ---- the base's flak ------------------------------------------------------------------------

#[test]
fn the_okw_base_flak_turns_all_the_way_round_and_is_called_so() {
    assert_eq!(
        building_display_name(Faction::Okw, BuildingKind::BaseBunker),
        "Flak 38 Emplacement"
    );
    let Some(l) = live() else { return };
    let mut hit = 0;
    for step in 0..8 {
        let yaw = step as f32 * std::f32::consts::FRAC_PI_4;
        let mut w = SimWorld::from_map_with_setup(
            gameplay_tests::test_map(false),
            l.db.clone(),
            &MatchSetup {
                seed: 1,
                players: vec![(0, Faction::Okw), (1, Faction::Soviet)],
            },
        );
        w.squads.clear();
        w.buildings
            .retain(|b| b.kind != BuildingKind::BaseBunker || b.owner == 0);
        let Some(first) = w
            .buildings
            .iter()
            .position(|b| b.kind == BuildingKind::BaseBunker)
        else {
            panic!("the base has no flak");
        };
        let keep = w.buildings[first].id;
        w.buildings
            .retain(|b| b.kind != BuildingKind::BaseBunker || b.id == keep);
        let b = w.buildings.iter_mut().find(|b| b.id == keep).unwrap();
        (b.x, b.z) = (0.0, 0.0);
        let (x, z) = (yaw.psin() * 20.0, yaw.pcos() * 20.0);
        let foe = spawn(&mut w, &l, 1, "conscript_squad_mp", x, z, 0.0).unwrap();
        let hp = w.squads[&foe].total_hp();
        for _ in 0..10 * SIM_TICK_HZ {
            if w.squads.contains_key(&foe) {
                let hps = w.squads[&foe].model_hps.clone();
                put(&mut w, foe, x, z, 0.0);
                w.squads.get_mut(&foe).unwrap().model_hps = hps;
                w.squads.get_mut(&foe).unwrap().hold_fire = true;
            }
            w.step();
        }
        hit += usize::from(w.squads.get(&foe).is_none_or(|s| s.total_hp() < hp));
    }
    assert_eq!(hit, 8, "of eight directions");
}
