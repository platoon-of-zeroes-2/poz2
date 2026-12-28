//! Milestone 42 lane A: howitzer emplacements and the Airborne Rally Point, British Brace and
//! fighting positions, OKW sWS trucks, US vehicle-crew repairs, retail construction rates,
//! walking medics, heavy craters and plane-crash pits.
use poz2_map::portable_math::PortableMath;
use crate::*;
use crate::commanders::anti_aircraft::{
    AIRCRAFT_HP, PLANE_CRASH_DAMAGE, PLANE_CRASH_GLIDE_SECS, PLANE_CRASH_PIT_DEPTH_M,
    PLANE_CRASH_RADIUS_M, PLANE_CRASH_SMOKE_SECS,
};
use crate::construction::construction_rates::{
    load_retail_construct_rate, retail_construct_rate, RETAIL_CONSTRUCT_RATES,
};
use crate::construction::emplacement_brace::{
    BRACE_ARMOR_ADD, BRACE_DAMAGE_MULT, BRACE_DURATION_SECS, BRACE_HEALTH_MAX_MULT,
    BRACE_RECHARGE_SECS,
};
use crate::construction::engineer_constructions::{
    howitzer_emplacement_squad, HOWITZER_EMPLACEMENTS, RALLY_POINT_EBP, RALLY_POINT_REINFORCE_M,
    RALLY_POINT_RETREAT_DELAY_SECS,
};
use crate::garrison::fighting_positions::{
    FIGHTING_POSITION_MG_COST_MUN, FIGHTING_POSITION_SQUAD_SLOTS,
};
use crate::indirect::craters::{
    HEAVY_CRATER_RADIUS_M,
};
use crate::squads::medic_runners::{AMBULANCE_RUNNERS, MedicRunnerSource, MedicRunnerState};
use crate::vehicles::vehicle_crew_repair::{
    VEHICLE_CREW_AUTO_REPAIR_RADIUS_M, VEHICLE_CREW_ELITE_REPAIR_BONUS,
    VEHICLE_CREW_REPAIR_HP_PER_MAN_SEC, VEHICLE_CREW_VET2_REPAIR_BONUS,
};
use poz2_rgd::{RgdFile, RgdValue};

// ---- helpers ------------------------------------------------------------------------

fn live_vfs() -> Option<poz2_vfs::Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    poz2_vfs::Vfs::mount(&dir, "english").ok()
}

fn world(f0: Faction, f1: Faction) -> SimWorld {
    world_with_db(ArmyStatsDb::defaults(), f0, f1)
}

fn world_with_db(db: ArmyStatsDb, f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        db,
        &MatchSetup {
            seed: 4242,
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

fn spawn(w: &mut SimWorld, player: PlayerId, sbps: &str) -> SquadId {
    let id = match roster_unit(sbps) {
        Some(unit) => {
            let bp = w.stats.roster_blueprint(unit);
            w.spawn_blueprint(player, bp).unwrap()
        }
        None => match w.stats.retail_unit_blueprint(sbps).cloned() {
            Some(bp) => w.spawn_blueprint(player, bp).unwrap(),
            None => {
                let role = match sbps {
                    "combat_engineer_squad_mp"
                    | "pioneer_squad_mp"
                    | "rear_echelon_squad_mp"
                    | "assault_pioneer_squad_mp"
                    | "sapper_squad_mp" => SquadRole::Pioneer,
                    _ => SquadRole::LineInfantry,
                };
                w.spawn_squad(player, role).unwrap()
            }
        },
    };
    let sq = w.squads.get_mut(&id).unwrap();
    sq.retail_squad = sbps.to_string();
    id
}

fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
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

/// Grant `player` the commander upgrade `upgrade` (`attrib/upgrade` stem).
fn unlock(w: &mut SimWorld, player: PlayerId, upgrade: &str) {
    let row = crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES
        .iter()
        .find(|r| r.upgrade == upgrade)
        .unwrap_or_else(|| panic!("no commander ability grants {upgrade}"));
    w.players[player as usize]
        .doctrine_unlocks
        .insert(row.rgd_path.to_string());
}

fn purse(w: &SimWorld, player: PlayerId) -> (f32, f32, f32) {
    let r = &w.players[player as usize].resources;
    (r.manpower, r.munitions, r.fuel)
}

fn row_of(ebp: &str) -> RetailConstructionRow {
    offline_retail_constructions()
        .iter()
        .find(|r| r.spec.ebp == ebp)
        .cloned()
        .unwrap_or_else(|| panic!("{ebp}"))
}

/// Order a fresh `builder_sbps` to build `ebp` at `(x, z)`; returns the defense id, the
/// builder and the price paid.
fn place_retail(
    w: &mut SimWorld,
    player: PlayerId,
    builder_sbps: &str,
    ebp: &str,
    x: f32,
    z: f32,
) -> (u32, SquadId, (f32, f32, f32)) {
    let builder = spawn(w, player, builder_sbps);
    put(w, builder, x - 3.0, z);
    hold_fire(w, builder);
    let before = purse(w, player);
    w.apply_commands(
        player,
        &[SimCommand::BuildRetailConstruction {
            squad_id: builder,
            ebp: ebp.to_string(),
            x,
            z,
            yaw: 0.3,
        }],
    );
    let after = purse(w, player);
    let id = w.field_defenses.last().map(|d| d.id).expect("placed");
    assert_eq!(
        w.retail_construction(id).map(|p| p.ebp.as_str()),
        Some(ebp),
        "{ebp} placed"
    );
    (
        id,
        builder,
        (before.0 - after.0, before.1 - after.1, before.2 - after.2),
    )
}

/// Step until field defense `id` is complete (or gone), at most `limit_secs`.
fn finish(w: &mut SimWorld, id: u32, limit_secs: f32) {
    for _ in 0..(limit_secs * SIM_TICK_HZ as f32) as u32 {
        w.step();
        match w.field_defenses.iter().find(|d| d.id == id) {
            Some(d) if d.build_progress >= 0.999 => return,
            None => return,
            _ => {}
        }
    }
    panic!("defense {id} never finished");
}

fn hp(w: &SimWorld, id: SquadId) -> f32 {
    w.squads.get(&id).map_or(0.0, |s| {
        s.model_hps.iter().take(s.models as usize).sum::<f32>()
    })
}

// ---- 1. howitzers and the rally point -------------------------------------------------

#[test]
fn howitzer_emplacements_and_the_rally_point_are_simulated_now() {
    for (ebp, sbps) in HOWITZER_EMPLACEMENTS {
        assert_ne!(
            construction_runtime(ebp),
            ConstructionRuntime::Unsimulated,
            "{ebp}"
        );
        assert_eq!(howitzer_emplacement_squad(ebp), Some(sbps));
    }
    assert_eq!(
        construction_runtime(RALLY_POINT_EBP),
        ConstructionRuntime::Bunker {
            mg: false,
            reinforce_m: RALLY_POINT_REINFORCE_M
        }
    );
    // Only the fire pit stays listed-only.
    let unsimulated: Vec<_> = offline_retail_constructions()
        .iter()
        .filter(|r| construction_runtime(&r.spec.ebp) == ConstructionRuntime::Unsimulated)
        .map(|r| r.spec.ebp.clone())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    assert_eq!(unsimulated, vec!["buildable_campfire_mp".to_string()]);
}

/// Build `ebp` with `builder` for `faction` (unlocking `upgrade`) and return the fielded gun.
fn build_howitzer(
    faction: Faction,
    builder: &str,
    upgrade: &str,
    ebp: &str,
) -> (SimWorld, SquadId, (f32, f32, f32)) {
    let enemy = if faction == Faction::Soviet {
        Faction::Wehrmacht
    } else {
        Faction::Soviet
    };
    let mut w = world(faction, enemy);
    unlock(&mut w, 0, upgrade);
    let (id, eng, paid) = place_retail(&mut w, 0, builder, ebp, -40.0, 30.0);
    let row = row_of(ebp);
    assert!(
        (paid.0 - row.spec.cost_mp).abs() < 1e-3 && (paid.2 - row.spec.cost_fuel).abs() < 1e-3,
        "{ebp} paid {paid:?}"
    );
    let d = w.field_defenses.iter().find(|d| d.id == id).unwrap();
    assert!(
        (d.build_time_secs - row.spec.build_secs).abs() < 1e-3,
        "{ebp} retail build time"
    );
    finish(&mut w, id, row.spec.build_secs * 2.0 + 60.0);
    steps(&mut w, 0.5);
    assert!(
        !w.field_defenses.iter().any(|d| d.id == id),
        "{ebp}: the site became the gun"
    );
    let site = w
        .howitzer_sites()
        .first()
        .cloned()
        .expect("a howitzer site");
    let gun = site.squad.expect("the crewed gun is fielded");
    let g = &w.squads[&gun];
    assert_eq!(g.retail_squad, howitzer_emplacement_squad(ebp).unwrap());
    assert!(g.models > 0, "crewed");
    assert!(dist_sq(g.x, g.z, -40.0, 30.0) < 0.01, "on its emplacement");
    assert!(!w.emplacement_counter_battery_on(gun), "it waits for its orders");
    put(&mut w, eng, -80.0, 30.0);
    (w, gun, paid)
}

#[test]
fn engineers_build_a_b4_that_fires_its_retail_barrage_and_digs_heavy_craters() {
    let (mut w, gun, paid) = build_howitzer(
        Faction::Soviet,
        "combat_engineer_squad_mp",
        "howtizer_203mm",
        "m1931_203mm_b-4_howitzer_artillery_commander_mp",
    );
    assert_eq!(paid, (100.0, 0.0, 50.0));
    let kit = w.squad_kit(&w.squads[&gun]).cloned().expect("the B-4 kit");
    let barrage = kit
        .abilities
        .iter()
        .find(|a| a.stem == "b4_203mm_barrage_commander_mp")
        .cloned()
        .expect("B-4 barrage");
    assert_eq!(
        (barrage.shells, barrage.damage, barrage.aoe_radius),
        (3, 400.0, 12.0)
    );
    assert_eq!(
        (barrage.range_min, barrage.range_max, barrage.recharge_secs),
        (35.0, 332.5, 90.0)
    );

    // The gun cannot be driven off its emplacement.
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: gun,
            x: 0.0,
            z: 0.0,
            facing: None,
        }],
    );
    steps(&mut w, 3.0);
    let g = &w.squads[&gun];
    assert!(
        dist_sq(g.x, g.z, -40.0, 30.0) < 0.01,
        "held on its emplacement"
    );

    // The barrage lands Light-cover (yellow) craters at the target (green cover is reserved for
    // heavy bombs, demolition charges, and crashed aircraft).
    let (tx, tz) = (60.0, 30.0);
    let craters_before = w.craters.len();
    w.apply_commands(
        0,
        &[SimCommand::ActivateSquadAbility {
            squad_id: gun,
            ability_stem: barrage.stem.clone(),
            target_x: tx,
            target_z: tz,
            target_squad: None,
            end_x: None,
            end_z: None,
        }],
    );
    steps(&mut w, 40.0);
    let new_craters: Vec<_> = w.craters.iter().skip(craters_before).collect();
    assert!(!new_craters.is_empty(), "the 203 mm shells dug craters");
    let c = new_craters[0];
    assert_eq!(
        w.cover_at(c.x, c.z),
        CoverLevel::Light,
        "yellow cover inside a B-4 shell crater"
    );
    assert!(!c.heavy_cover);
}

#[test]
fn ml20_and_both_lefh_emplacements_field_their_crewed_guns() {
    for (faction, builder, upgrade, ebp, stem, shells, dmg) in [
        (
            Faction::Soviet,
            "combat_engineer_squad_mp",
            "ml_20_howitzer_unlock",
            "m1937_152mm_ml_20_artillery_mp",
            "ml_20_152mm_barrage_ability_mp",
            9,
            200.0,
        ),
        (
            Faction::Wehrmacht,
            "pioneer_squad_mp",
            "howitzer_105mm_emplacement",
            "howitzer_105mm_le_fh18_mp",
            "howitzer_105mm_barrage_ability_mp",
            10,
            160.0,
        ),
        (
            Faction::Okw,
            "assault_pioneer_squad_mp",
            "howitzer_105mm_emplacement_okw",
            "okw_howitzer_105mm_le_fh18_mp",
            "howitzer_105mm_barrage_ability_mp",
            10,
            160.0,
        ),
    ] {
        let (w, gun, paid) = build_howitzer(faction, builder, upgrade, ebp);
        assert_eq!(paid, (160.0, 0.0, 50.0), "{ebp}");
        let kit = w.squad_kit(&w.squads[&gun]).cloned().expect("kit");
        let b = kit.abilities.iter().find(|a| a.stem == stem).expect(stem);
        assert_eq!(
            (
                b.shells,
                b.damage,
                b.aoe_radius,
                b.range_max,
                b.recharge_secs
            ),
            (shells, dmg, 8.0, 250.0, 70.0),
            "{ebp}"
        );
    }
}

#[test]
fn a_built_howitzer_answers_enemy_barrages_once_told_to() {
    let (mut w, gun, _) = build_howitzer(
        Faction::Wehrmacht,
        "pioneer_squad_mp",
        "howitzer_105mm_emplacement",
        "howitzer_105mm_le_fh18_mp",
    );
    w.apply_commands(0, &[SimCommand::ToggleEmplacementCounterBattery { squad_id: gun }]);
    // A Soviet ML-20 fires from 120 m away: the leFH answers on its position.
    let ml20 = spawn(&mut w, 1, "m1937_152mm_ml_20_artillery_mp");
    put(&mut w, ml20, 80.0, 30.0);
    w.apply_commands(
        1,
        &[SimCommand::ActivateSquadAbility {
            squad_id: ml20,
            ability_stem: "ml_20_152mm_barrage_ability_mp".into(),
            target_x: -10.0,
            target_z: 0.0,
            target_squad: None,
            end_x: None,
            end_z: None,
        }],
    );
    let mut answered = false;
    for _ in 0..(30 * SIM_TICK_HZ) {
        w.step();
        if w.m23.barrages.iter().any(|b| b.squad_id == gun)
            || w.squads.get(&gun).is_some_and(|s| s.barrage_cd_secs > 0.0)
        {
            answered = true;
            break;
        }
    }
    assert!(answered, "counter-battery fire");
    // Switched off, it stays silent.
    w.apply_commands(
        0,
        &[SimCommand::ToggleEmplacementCounterBattery { squad_id: gun }],
    );
    assert!(!w.emplacement_counter_battery_on(gun));
    w.apply_commands(
        0,
        &[SimCommand::ToggleEmplacementCounterBattery { squad_id: gun }],
    );
    assert!(w.emplacement_counter_battery_on(gun));
}

#[test]
fn a_decrewed_howitzer_is_recrewed_and_held_on_its_emplacement_again() {
    let (mut w, gun, _) = build_howitzer(
        Faction::Soviet,
        "combat_engineer_squad_mp",
        "ml_20_howitzer_unlock",
        "m1937_152mm_ml_20_artillery_mp",
    );
    // Wipe the crew: the gun is left behind.
    {
        let g = w.squads.get_mut(&gun).unwrap();
        let n = g.models as usize;
        for m in g.model_hps.iter_mut().take(n.saturating_sub(1)) {
            *m = 0.0;
        }
    }
    let src = DamageSource::labeled(1, "test", SquadRole::LineInfantry, false);
    for _ in 0..12 {
        if w.squads.get(&gun).is_none_or(|g| g.models == 0) {
            break;
        }
        if w.hurt_and_record(gun, 500.0, &src) {
            w.cleanup_dead_squads(vec![gun]);
        }
        w.step();
    }
    steps(&mut w, 1.0);
    assert!(
        w.squads.get(&gun).is_none_or(|g| g.models == 0),
        "crew dead"
    );
    let drop = w
        .dropped_weapons
        .iter()
        .find(|d| dist_sq(d.x, d.z, -40.0, 30.0) < 36.0)
        .map(|d| d.id)
        .expect("the gun stays on its emplacement as a dropped team weapon");
    assert_eq!(w.howitzer_sites().len(), 1, "the site waits for a crew");
    // Conscripts recrew it; the new crew is held on the emplacement.
    let con = spawn(&mut w, 0, "conscript_squad_mp");
    put(&mut w, con, -44.0, 30.0);
    w.apply_commands(
        0,
        &[SimCommand::RecrewWeapon {
            squad_id: con,
            drop_id: drop,
        }],
    );
    let mut held = None;
    for _ in 0..(20 * SIM_TICK_HZ) {
        w.step();
        if let Some(id) = w.howitzer_sites().first().and_then(|s| s.squad) {
            held = Some(id);
            break;
        }
    }
    let crew = held.expect("the recrewed gun is held on the site");
    assert_eq!(
        w.squads[&crew].retail_squad,
        "m1937_152mm_ml_20_artillery_mp"
    );
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: crew,
            x: 0.0,
            z: 0.0,
            facing: None,
        }],
    );
    steps(&mut w, 2.0);
    let g = &w.squads[&crew];
    assert!(dist_sq(g.x, g.z, -40.0, 30.0) < 0.01);
}

#[test]
fn the_airborne_rally_point_reinforces_heals_and_takes_retreats() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    unlock(&mut w, 0, "rally_point");
    let (id, eng, paid) = place_retail(
        &mut w,
        0,
        "combat_engineer_squad_mp",
        RALLY_POINT_EBP,
        30.0,
        -20.0,
    );
    assert_eq!(paid, (100.0, 0.0, 15.0));
    assert_eq!(
        w.field_defenses.iter().find(|d| d.id == id).unwrap().max_hp,
        240.0
    );
    finish(&mut w, id, 400.0);
    put(&mut w, eng, -60.0, -20.0);
    steps(&mut w, 1.0);
    // Reinforcement within 20 m of it.
    assert!(
        w.retail_reinforce_anchors()
            .iter()
            .any(|&(t, x, z, r2)| t == 0 && (x, z) == (30.0, -20.0) && (r2 - 400.0).abs() < 1e-3)
    );
    // Its medics walk out.
    assert!(
        w.attendants.iter().any(|a| a.source
            == crate::attendants::AttendantSource::FieldDefense(id)
            && a.kind == crate::attendants::AttendantKind::Medic),
        "rally-point medics"
    );
    assert!(w.active_medics.iter().any(|m| {
        m.source
            == MedicRunnerSource::Attendant {
                attendant_id: w
                    .attendants
                    .iter()
                    .find(|a| a.source == crate::attendants::AttendantSource::FieldDefense(id))
                    .unwrap()
                    .id,
            }
    }));
    // The retreat point opens 10 s after it stands; nearer squads retreat to it.
    let hq = (w.players[0].hq_x, w.players[0].hq_z);
    let (sx, sz) = (40.0, -20.0);
    w.m42.rally_points_since.insert(id, w.tick);
    assert_eq!(w.retreat_destination(0, sx, sz), hq, "not yet open");
    steps(&mut w, RALLY_POINT_RETREAT_DELAY_SECS + 0.5);
    assert_eq!(w.retreat_destination(0, sx, sz), (30.0, -20.0));
    assert_eq!(
        w.retreat_destination(0, hq.0, hq.1),
        hq,
        "the HQ stays nearer for squads at home"
    );
    assert_eq!(
        w.retreat_destination(1, sx, sz),
        (w.players[1].hq_x, w.players[1].hq_z),
        "only its owner"
    );
    // Destroyed, it is gone as a retreat point.
    w.field_defenses
        .iter_mut()
        .find(|d| d.id == id)
        .unwrap()
        .destroyed = true;
    steps(&mut w, 0.5);
    assert_eq!(w.retreat_destination(0, sx, sz), hq);
}

// ---- 2. Brace and fighting positions ----------------------------------------------------

fn british_emplacement(w: &mut SimWorld, kind: FieldDefenseKind, x: f32, z: f32) -> u32 {
    let id = 9000 + w.field_defenses.len() as u32;
    w.field_defenses.push(FieldDefense {
        id,
        owner: 0,
        team: 0,
        faction: Faction::British,
        kind,
        x,
        z,
        yaw: 0.0,
        hp: kind.max_hp(),
        max_hp: kind.max_hp(),
        build_progress: 1.0,
        build_time_secs: 1.0,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: crate::protocol::BunkerUpgrade::None,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    });
    id
}

#[test]
fn british_brace_quarters_damage_holds_fire_and_recharges() {
    let mut w = world(Faction::British, Faction::Wehrmacht);
    let bofors = british_emplacement(&mut w, FieldDefenseKind::Bofors, 0.0, 0.0);
    let hp0 = w.field_defenses.iter().find(|d| d.id == bofors).unwrap().hp;
    // An enemy squad in range: the Bofors fires when not braced.
    let gren = spawn(&mut w, 1, "grenadier_squad_mp");
    put(&mut w, gren, 25.0, 0.0);
    hold_fire(&mut w, gren);

    assert!(w.brace_emplacement(0, bofors));
    assert!(w.defense_braced(bofors));
    assert!(!w.brace_emplacement(0, bofors), "already braced");
    // A quarter of every hit while braced, and a Bofors takes hits twice (BUG-628, M86).
    let twice = crate::combat::situational_modifiers::EMPLACEMENT_RECEIVED_DAMAGE;
    w.damage_field_defense(bofors, 100.0);
    let hp1 = w.field_defenses.iter().find(|d| d.id == bofors).unwrap().hp;
    assert!(
        (hp0 - hp1 - 100.0 * twice * BRACE_DAMAGE_MULT).abs() < 1e-3,
        "took {}",
        hp0 - hp1
    );
    // Holds its fire.
    let mut shots = 0;
    for _ in 0..(10 * SIM_TICK_HZ) {
        w.step();
        shots += w.last_shots.iter().filter(|s| s.from == (0.0, 0.0)).count();
    }
    assert_eq!(shots, 0, "braced emplacements hold fire");
    steps(&mut w, BRACE_DURATION_SECS - 10.0 + 0.25);
    assert!(!w.defense_braced(bofors), "20 s");
    let hp2 = w.field_defenses.iter().find(|d| d.id == bofors).unwrap().hp;
    w.damage_field_defense(bofors, 100.0);
    let hp3 = w.field_defenses.iter().find(|d| d.id == bofors).unwrap().hp;
    assert!((hp2 - hp3 - 100.0 * twice).abs() < 1e-3, "full damage again");
    let mut fired = false;
    for _ in 0..(10 * SIM_TICK_HZ) {
        w.step();
        if w.last_shots.iter().any(|s| s.from == (0.0, 0.0)) {
            fired = true;
            break;
        }
    }
    assert!(fired, "fires again after the brace");
    // 75 s recharge.
    assert!(!w.brace_emplacement(0, bofors), "recharging");
    assert!(w.brace_cooldown_secs(bofors) > 0.0);
    steps(&mut w, BRACE_RECHARGE_SECS);
    w.apply_commands(0, &[SimCommand::BraceEmplacement { defense_id: bofors }]);
    assert!(w.defense_braced(bofors), "ready again after 75 s");

    // The 17-pounder and the mortar pit brace; a non-British bunker does not.
    let pdr = british_emplacement(&mut w, FieldDefenseKind::SeventeenPounder, 0.0, 20.0);
    let pit = british_emplacement(&mut w, FieldDefenseKind::MortarPit, 0.0, -20.0);
    assert!(w.brace_emplacement(0, pdr));
    assert!(w.brace_emplacement(0, pit));
    let sandbags = british_emplacement(&mut w, FieldDefenseKind::Sandbags, 20.0, 20.0);
    assert!(!w.brace_emplacement(0, sandbags));
    assert!(!w.brace_emplacement(1, pdr), "only the owner");
}

#[test]
fn fighting_positions_take_one_squad_in_heavy_cover_and_mount_a_50_cal() {
    let mut w = world(Faction::UsForces, Faction::Wehrmacht);
    let (fp, eng, paid) = place_retail(
        &mut w,
        0,
        "rear_echelon_squad_mp",
        "fighting_position_mp",
        20.0,
        0.0,
    );
    assert_eq!(paid, (125.0, 0.0, 0.0));
    finish(&mut w, fp, 200.0);
    put(&mut w, eng, -60.0, 0.0);
    assert!(w.is_fighting_position(fp));
    let rifles = spawn(&mut w, 0, "riflemen_squad_mp");
    put(&mut w, rifles, 5.0, 0.0);
    hold_fire(&mut w, rifles);
    let other = spawn(&mut w, 0, "riflemen_squad_mp");
    put(&mut w, other, 5.0, 5.0);
    w.apply_commands(
        0,
        &[SimCommand::GarrisonFightingPosition {
            squad_id: rifles,
            defense_id: fp,
        }],
    );
    assert_eq!(w.fighting_position_occupant(fp), Some(rifles));
    assert!(
        !w.order_garrison_fighting_position(0, other, fp),
        "one squad only"
    );
    let mut seated = false;
    for _ in 0..(20 * SIM_TICK_HZ) {
        w.step();
        if w.in_fighting_position(rifles) {
            seated = true;
            break;
        }
    }
    assert!(seated, "walked into the position");
    // Heavy cover from every side.
    let sq = w.squads[&rifles].clone();
    for (ax, az) in [(60.0, 0.0), (-20.0, 0.0), (20.0, 40.0), (20.0, -40.0)] {
        assert_eq!(
            w.effective_cover_against(&sq, ax, az).0,
            CoverLevel::Heavy,
            "from ({ax}, {az})"
        );
    }
    // The retail .50 cal upgrade (60 munitions) arms it.
    let mun = purse(&w, 0).1;
    w.apply_commands(
        0,
        &[SimCommand::UpgradeBunker {
            defense_id: fp,
            upgrade: crate::protocol::BunkerUpgrade::Mg,
        }],
    );
    assert_eq!(mun - purse(&w, 0).1, FIGHTING_POSITION_MG_COST_MUN);
    // BUG-277 (M69): 20 s of work, like every bunker upgrade.
    steps(&mut w, crate::base::bunker_upgrades::BUNKER_UPGRADE_SECS + 0.5);
    assert_eq!(
        w.field_defenses
            .iter()
            .find(|d| d.id == fp)
            .unwrap()
            .bunker_upgrade,
        crate::protocol::BunkerUpgrade::Mg
    );
    // Ordered away, the squad leaves the position.
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: rifles,
            x: -30.0,
            z: 0.0,
            facing: None,
        }],
    );
    steps(&mut w, 10.0);
    assert_eq!(w.fighting_position_occupant(fp), None);
}

// ---- 3. OKW sWS trucks ----------------------------------------------------------------

#[test]
fn okw_headquarters_drive_out_on_an_sws_truck_and_unpack_on_site() {
    let mut w = world(Faction::Okw, Faction::Soviet);
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    let site = (hx + 30.0, hz + 20.0);
    let before = purse(&w, 0);
    let squads_before: std::collections::BTreeSet<SquadId> = w.squads.keys().copied().collect();
    w.apply_commands(
        0,
        &[SimCommand::BuildStructure {
            kind: BuildingKind::Barracks,
            x: site.0,
            z: site.1,
        }],
    );
    // PT-07: with no truck at hand the headquarters makes one, at its own price and time.
    let (mp, fuel) = building_cost_for_faction(Faction::Okw, BuildingKind::Barracks);
    let sws = roster_unit(SWS_TRUCK_SBPS).unwrap();
    let after = purse(&w, 0);
    assert_eq!(
        (before.0 - after.0, before.2 - after.2),
        (mp + sws.manpower, fuel + sws.fuel),
        "the HQ price and the truck's are paid at the order"
    );
    assert_eq!(
        base_building_price(Faction::Okw, BuildingKind::Barracks),
        (mp + sws.manpower, fuel + sws.fuel)
    );
    assert!(w.squads.keys().all(|id| squads_before.contains(id)), "no truck out of thin air");
    let ordered = after;
    steps(&mut w, 5.0);
    assert!(w.squads.keys().all(|id| squads_before.contains(id)), "still being made");
    steps(&mut w, 13.0);
    let after = purse(&w, 0);
    assert!(after.0 >= ordered.0, "nothing more is paid");
    assert!(
        !w.buildings.iter().any(|b| b.kind == BuildingKind::Barracks),
        "nothing placed yet"
    );
    let truck = *w
        .squads
        .keys()
        .find(|id| !squads_before.contains(id))
        .expect("an sWS truck");
    assert_eq!(w.squads[&truck].retail_squad, "sws_halftrack_squad_mp");
    assert!(w.sws_dispatch_pending(0, BuildingKind::Barracks));
    // A second order is refused while the truck drives.
    w.apply_commands(
        0,
        &[SimCommand::BuildStructure {
            kind: BuildingKind::Barracks,
            x: site.0,
            z: site.1,
        }],
    );
    assert_eq!(purse(&w, 0).0, after.0);
    // It drives there and unpacks.
    let start = (w.squads[&truck].x, w.squads[&truck].z);
    let mut unpacked = None;
    for _ in 0..(90 * SIM_TICK_HZ) {
        w.step();
        if let Some(b) = w
            .buildings
            .iter()
            .find(|b| b.kind == BuildingKind::Barracks && b.owner == 0)
        {
            unpacked = Some(b.id);
            break;
        }
    }
    let bid = unpacked.expect("the truck unpacked");
    let b = w.buildings.iter().find(|b| b.id == bid).unwrap();
    assert!(
        dist_sq(b.x, b.z, site.0, site.1) < 0.01,
        "on the ordered site"
    );
    assert!(
        dist_sq(start.0, start.1, site.0, site.1) > 100.0,
        "it had to drive"
    );
    assert!(!w.squads.contains_key(&truck), "the truck became the HQ");
    assert!(w.sws_setups.contains(&bid), "setting up");
    assert!(!w.sws_dispatch_pending(0, BuildingKind::Barracks));
    steps(
        &mut w,
        building_build_secs_for_faction(Faction::Okw, BuildingKind::Barracks) + 2.0,
    );
    assert!(
        w.buildings
            .iter()
            .find(|b| b.id == bid)
            .unwrap()
            .is_complete(),
        "set up"
    );
}

#[test]
fn an_sws_truck_destroyed_on_the_way_never_becomes_an_hq() {
    let mut w = world(Faction::Okw, Faction::Soviet);
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    let before: std::collections::BTreeSet<SquadId> = w.squads.keys().copied().collect();
    w.apply_commands(
        0,
        &[SimCommand::BuildStructure {
            kind: BuildingKind::SupportDepot,
            x: hx + 40.0,
            z: hz,
        }],
    );
    steps(&mut w, 18.0);
    let truck = *w
        .squads
        .keys()
        .find(|id| !before.contains(id))
        .expect("truck");
    steps(&mut w, 1.0);
    let src = DamageSource::labeled(1, "test", SquadRole::AtGun, false);
    for _ in 0..10 {
        if !w.squads.contains_key(&truck) {
            break;
        }
        if w.hurt_and_record(truck, 400.0, &src) {
            w.cleanup_dead_squads(vec![truck]);
        }
    }
    steps(&mut w, 30.0);
    assert!(!w.squads.contains_key(&truck), "destroyed");
    assert!(!w.sws_dispatch_pending(0, BuildingKind::SupportDepot));
    assert!(
        !w.buildings
            .iter()
            .any(|b| b.kind == BuildingKind::SupportDepot && b.owner == 0)
    );
}

// ---- 4. US vehicle crews --------------------------------------------------------------

#[test]
fn usf_crew_dismounts_only_when_stopped_auto_repairs_and_reboards() {
    let mut w = world(Faction::UsForces, Faction::Wehrmacht);
    let sherman = spawn(&mut w, 0, "m4a3_sherman_squad_mp");
    put(&mut w, sherman, -30.0, 0.0);
    // Moving: refused.
    w.squads.get_mut(&sherman).unwrap().cur_speed = 4.0;
    let before: std::collections::BTreeSet<SquadId> = w.squads.keys().copied().collect();
    w.apply_commands(0, &[SimCommand::DismountVehicleCrew { squad_id: sherman }]);
    assert_eq!(w.squads.len(), before.len(), "a moving tank keeps its crew");
    // Stopped: the four-man crew climbs out beside it.
    w.squads.get_mut(&sherman).unwrap().cur_speed = 0.0;
    w.apply_commands(0, &[SimCommand::DismountVehicleCrew { squad_id: sherman }]);
    let crew = *w
        .squads
        .keys()
        .find(|id| !before.contains(id))
        .expect("crew");
    assert_eq!(w.squads[&crew].retail_squad, "vehicle_crew_squad_mp");
    assert!(w.squads[&sherman].abandoned_vehicle, "parked, unmanned");
    assert_eq!(w.squads[&sherman].owner, 0, "still the US player's");

    // Damage and an engine critical; the crew mends it at 1.6 hp per man per second once
    // 8 s out of combat.
    {
        let s = w.squads.get_mut(&sherman).unwrap();
        apply_damage_to_squad(s, 120.0);
        s.engine_damaged = true;
    }
    let rate = w.vehicle_crew_repair_rate(&w.squads[&crew]);
    assert!(
        (rate - 4.0 * VEHICLE_CREW_REPAIR_HP_PER_MAN_SEC).abs() < 1e-4,
        "rate {rate}"
    );
    w.squads.get_mut(&crew).unwrap().last_combat_tick = Some(w.tick);
    let hp0 = hp(&w, sherman);
    steps(&mut w, 4.0);
    assert!(
        (hp(&w, sherman) - hp0).abs() < 1e-3,
        "no repair while in combat"
    );
    steps(&mut w, 6.0);
    let hp1 = hp(&w, sherman);
    assert!(hp1 > hp0, "auto repair started");
    steps(&mut w, 10.0);
    let gained = hp(&w, sherman) - hp1;
    assert!(
        (gained - rate * 10.0).abs() < rate * 0.5,
        "{gained} hp in 10 s at {rate} hp/s"
    );
    steps(&mut w, 120.0);
    let s = &w.squads[&sherman];
    assert!(
        s.current_model_hp >= s.hp_per_model - 0.2,
        "repaired to full"
    );
    assert!(!s.engine_damaged, "the critical cleared at full health");

    // Back in, it drives again.
    w.apply_commands(
        0,
        &[SimCommand::RecrewVehicle {
            squad_id: crew,
            vehicle_id: sherman,
        }],
    );
    steps(&mut w, 6.0);
    assert!(!w.squads.contains_key(&crew), "crew re-boarded");
    assert!(!w.squads[&sherman].abandoned_vehicle);
}

// ---- 5. construction rates ------------------------------------------------------------

#[test]
fn retail_construction_rates_by_army_and_veterancy() {
    for sbps in [
        "combat_engineer_squad_mp",
        "pioneer_squad_mp",
        "rear_echelon_squad_mp",
        "assault_pioneer_squad_mp",
        "sapper_squad_mp",
    ] {
        assert_eq!(retail_construct_rate(sbps, 0), 1.0, "{sbps}");
    }
    assert!((retail_construct_rate("sapper_squad_mp", 2) - 1.3).abs() < 1e-5);
    assert!((retail_construct_rate("sapper_squad_mp", 1) - 1.0).abs() < 1e-5);
    assert!((retail_construct_rate("assault_pioneer_squad_mp", 4) - 1.25).abs() < 1e-4);
    assert!((retail_construct_rate("conscript_squad_mp", 1) - 1.35).abs() < 1e-5);
    assert!((retail_construct_rate("assault_engineer_squad_mp", 3) - 1.5).abs() < 1e-5);

    // Two Sapper squads build the same unlocked construction: the Vet 2 one 30% faster.
    let probe = world(Faction::British, Faction::Wehrmacht);
    let mut probe = probe;
    let s = spawn(&mut probe, 0, "sapper_squad_mp");
    let ebp = probe
        .squad_retail_constructions(s)
        .into_iter()
        .filter(|v| v.unlocked && v.simulated && v.build_secs >= 20.0)
        .min_by(|a, b| a.build_secs.total_cmp(&b.build_secs))
        .map(|v| v.spec.ebp)
        .expect("a sapper construction");
    let progress = |vet: u8| {
        let mut w = world(Faction::British, Faction::Wehrmacht);
        let (id, sap, _) = place_retail(&mut w, 0, "sapper_squad_mp", &ebp, 0.0, 0.0);
        w.squads.get_mut(&sap).unwrap().vet_level = vet;
        assert!(
            (w.squad_construct_rate(sap) - retail_construct_rate("sapper_squad_mp", vet)).abs()
                < 1e-6
        );
        steps(&mut w, 12.0);
        w.field_defenses
            .iter()
            .find(|d| d.id == id)
            .unwrap()
            .build_progress
    };
    let (p0, p2) = (progress(0), progress(2));
    assert!(p0 > 0.0);
    // Both walk the same 3 m first, so compare the gain after the first touch.
    assert!(p2 > p0 * 1.2, "vet 2 {p2} vs vet 0 {p0}");
}

// ---- 6. walking medics, craters and plane crashes ---------------------------------------

/// Milestone 57 (BUG-125): retail ambulances heal in an area from the vehicle; no medics
/// jog out of them. The runners of Milestone 42 are off (`squads::dismounted_crews::AMBULANCE_SENDS_RUNNERS`).
#[test]
fn ambulance_heals_without_runners() {
    const { assert!(!crate::squads::dismounted_crews::AMBULANCE_SENDS_RUNNERS) };
    let _ = AMBULANCE_RUNNERS;
    let mut w = world(Faction::UsForces, Faction::Wehrmacht);
    let amb = spawn(&mut w, 0, "dodge_wc51_ambulance_squad_mp");
    put(&mut w, amb, 0.0, 0.0);
    w.squads.get_mut(&amb).unwrap().ambulance_heal_active = true;
    let rifles = spawn(&mut w, 0, "riflemen_squad_mp");
    put(&mut w, rifles, 12.0, 0.0);
    hold_fire(&mut w, rifles);
    apply_damage_to_squad(w.squads.get_mut(&rifles).unwrap(), 30.0);
    let hurt = w.squads[&rifles].model_hps.iter().sum::<f32>();
    steps(&mut w, 6.0);
    assert!(
        !w.active_medics
            .iter()
            .any(|m| m.source == MedicRunnerSource::Ambulance { squad_id: amb }),
        "no runners"
    );
    assert!(
        !w.active_medics
            .iter()
            .any(|m| matches!(m.state, MedicRunnerState::Jogging))
    );
    assert!(
        w.squads[&rifles].model_hps.iter().sum::<f32>() > hurt,
        "the heal area still heals"
    );
}

#[test]
fn building_medics_show_up_as_walking_medics() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let id = 777;
    w.field_defenses.push(FieldDefense {
        id,
        owner: 0,
        team: 0,
        faction: Faction::Wehrmacht,
        kind: FieldDefenseKind::Bunker,
        x: -30.0,
        z: 10.0,
        yaw: 0.0,
        hp: 480.0,
        max_hp: 480.0,
        build_progress: 1.0,
        build_time_secs: 1.0,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: crate::protocol::BunkerUpgrade::Medic,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    });
    steps(&mut w, 1.0);
    let medics: Vec<_> = w
        .active_medics
        .iter()
        .filter(|m| matches!(m.source, MedicRunnerSource::Attendant { .. }) && m.home_x == -30.0)
        .collect();
    assert_eq!(
        medics.len(),
        crate::attendants::BUNKER_MEDICS,
        "the Medic Station's three medics"
    );
    assert!(
        medics
            .iter()
            .all(|m| m.owner == 0 && m.faction == Faction::Wehrmacht)
    );
}

#[test]
fn small_craters_give_light_cover_and_heavy_shells_dig_green_pits() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.spawn_crater(-40.0, -40.0, 4.0);
    assert_eq!(
        w.cover_at(-40.0, -40.0),
        CoverLevel::Light,
        "a mortar crater is yellow cover"
    );
    w.spawn_crater(40.0, -40.0, 8.0);
    assert_eq!(
        w.cover_at(40.0, -40.0),
        CoverLevel::Light,
        "an 8 m blast of no heavy gun (105 mm) leaves yellow cover"
    );
    w.spawn_crater(40.0, 40.0, 12.0);
    assert_eq!(
        w.cover_at(40.0, 40.0),
        CoverLevel::Heavy,
        "a 203 mm crater is green cover"
    );
    let c = w.craters.last().unwrap();
    assert!(c.heavy_cover && (c.radius - HEAVY_CRATER_RADIUS_M).abs() < 1e-4);
    // Heavy crater cover holds from every side.
    let rifles = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, rifles, 40.0, 40.0);
    {
        let s = w.squads.get_mut(&rifles).unwrap();
        s.slot_offsets = vec![(0.0, 0.0); s.models as usize];
    }
    let sq = w.squads[&rifles].clone();
    for (ax, az) in [(80.0, 40.0), (0.0, 40.0), (40.0, 80.0), (40.0, 0.0)] {
        assert_eq!(
            w.effective_cover_against(&sq, ax, az).0,
            CoverLevel::Heavy,
            "from ({ax}, {az})"
        );
    }
}

#[test]
fn a_plane_shot_down_digs_a_heavy_cover_crash_pit_and_smokes() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let plane = w.launch_smoke_run(0, (-20.0, 0.0), (20.0, 0.0), "Smoke Bombs".into());
    steps(&mut w, 1.0);
    assert_eq!(w.aircraft_hp(plane), AIRCRAFT_HP);
    let (px, pz, yaw) = {
        let a = w.active_aircraft.iter().find(|a| a.id == plane).unwrap();
        (a.x, a.z, a.yaw)
    };
    // A Soviet squad under the glide path takes the crash.
    let victim = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    let glide = SMOKE_PLANE_SPEED_MPS * PLANE_CRASH_GLIDE_SECS;
    let (cx, cz) = (px + yaw.psin() * glide, pz + yaw.pcos() * glide);
    put(&mut w, victim, cx, cz);
    let hp0 = hp(&w, victim);
    assert!(
        w.damage_aircraft(plane, 400.0, Some(1)).is_none(),
        "still flying"
    );
    assert!((w.aircraft_hp(plane) - 600.0).abs() < 1e-3);
    let site = w.damage_aircraft(plane, 700.0, Some(1)).expect("shot down");
    assert!(
        !w.active_aircraft.iter().any(|a| a.id == plane),
        "the plane is gone"
    );
    assert!(
        dist_sq(site.x, site.z, cx, cz) < 1.0,
        "it crashed ahead on its track"
    );
    assert_eq!(site.yaw, yaw);
    assert_eq!(site.remaining_smoke_secs, PLANE_CRASH_SMOKE_SECS);
    assert_eq!(w.plane_crashes.len(), 1);
    assert!(hp(&w, victim) < hp0, "the crash hurt the squad below");
    // A deep green-cover pit.
    let pit = w
        .craters
        .iter()
        .find(|c| Some(c.id) == site.crater_id)
        .expect("impact pit");
    assert!(pit.heavy_cover && pit.depth >= PLANE_CRASH_PIT_DEPTH_M - 1e-3);
    assert_eq!(w.cover_at(site.x, site.z), CoverLevel::Heavy);
    // The wreck smokes down.
    steps(&mut w, 5.0);
    assert!((w.plane_crashes[0].remaining_smoke_secs - (PLANE_CRASH_SMOKE_SECS - 5.0)).abs() < 0.2);
}

#[test]
fn anti_aircraft_fire_brings_planes_down() {
    let mut w = world(Faction::Wehrmacht, Faction::UsForces);
    // BUG-710: ordinary infantry ("*_squad_mp") and un-upgraded M5 halftracks never shoot AA,
    // while genuine AA platforms (quad .50 upgrade, M15A1, Ostwind, Centaur, Flak HT) do.
    let rifles = spawn(&mut w, 1, "riflemen_squad_mp");
    assert!(!SimWorld::squad_fires_anti_aircraft(&w.squads[&rifles]));
    let plain_m5 = spawn(&mut w, 1, "m5_halftrack_squad_mp");
    assert!(!SimWorld::squad_fires_anti_aircraft(&w.squads[&plain_m5]));
    let centaur = spawn(&mut w, 1, "centaur_aa_tank_squad_mp");
    assert!(SimWorld::squad_fires_anti_aircraft(&w.squads[&centaur]));
    w.squads.remove(&rifles);
    w.squads.remove(&plain_m5);
    w.squads.remove(&centaur);
    // US quad .50 half-tracks along the line.
    for x in [-30.0, -10.0, 10.0, 30.0] {
        let aa = spawn(&mut w, 1, "m5_halftrack_squad_mp");
        put(&mut w, aa, x, 6.0);
        w.squads.get_mut(&aa).unwrap().has_quad_fifty = true;
        assert!(SimWorld::squad_fires_anti_aircraft(&w.squads[&aa]));
    }
    // A fresh 1000 hp Stuka crossing at 50 m/s takes fire but gets through one pass.
    let plane = w.launch_smoke_run(0, (-40.0, 0.0), (40.0, 0.0), "Smoke Bombs".into());
    let mut lowest = AIRCRAFT_HP;
    for _ in 0..(30 * SIM_TICK_HZ) {
        w.step();
        if !w.active_aircraft.iter().any(|a| a.id == plane) {
            break;
        }
        lowest = lowest.min(w.aircraft_hp(plane));
    }
    assert!(
        lowest < AIRCRAFT_HP - 50.0,
        "the AA guns hit the plane: {lowest} hp left"
    );
    assert!(
        w.plane_crashes.is_empty(),
        "one pass of four quads does not down a Stuka"
    );

    // A damaged plane on its next pass is brought down.
    let plane = w.launch_smoke_run(0, (-40.0, 0.0), (40.0, 0.0), "Smoke Bombs".into());
    w.step();
    w.damage_aircraft(plane, AIRCRAFT_HP - 60.0, Some(1));
    let mut down = false;
    for _ in 0..(30 * SIM_TICK_HZ) {
        w.step();
        if !w.plane_crashes.is_empty() {
            down = true;
            break;
        }
    }
    assert!(down, "the AA guns brought it down");

    // A Flak emplacement under the track fires too.
    let mut w = world(Faction::Soviet, Faction::Okw);
    unlock_flak(&mut w);
    let (flak, eng, _) = place_retail(
        &mut w,
        1,
        "assault_pioneer_squad_mp",
        "flak_emplacement",
        0.0,
        8.0,
    );
    finish(&mut w, flak, 400.0);
    put(&mut w, eng, 80.0, 80.0);
    let plane = w.launch_smoke_run(0, (-40.0, 0.0), (40.0, 0.0), "Il-2 Smoke".into());
    let mut lowest = AIRCRAFT_HP;
    for _ in 0..(30 * SIM_TICK_HZ) {
        w.step();
        if !w.active_aircraft.iter().any(|a| a.id == plane) {
            break;
        }
        lowest = lowest.min(w.aircraft_hp(plane));
    }
    assert!(lowest < AIRCRAFT_HP, "the flak emplacement hit the plane");
}

/// Grant player 1 whatever upgrade the retail `flak_emplacement` needs.
fn unlock_flak(w: &mut SimWorld) {
    for up in row_of("flak_emplacement").spec.req_upgrades.clone() {
        unlock(w, 1, &up);
    }
}

#[test]
fn world_snapshot_round_trips_m42_state() {
    let mut w = world(Faction::British, Faction::Wehrmacht);
    let bofors = british_emplacement(&mut w, FieldDefenseKind::Bofors, 0.0, 0.0);
    w.brace_emplacement(0, bofors);
    let plane = w.launch_smoke_run(0, (-20.0, 0.0), (20.0, 0.0), "Smoke Bombs".into());
    steps(&mut w, 0.5);
    w.damage_aircraft(plane, 2000.0, Some(1));
    let mut back = SimWorld::from_snapshot_bytes(&w.snapshot_bytes().unwrap()).unwrap();
    assert_eq!(back.state_hash(), w.state_hash());
    assert_eq!(back.plane_crashes.len(), 1);
    assert!(back.defense_braced(bofors));
    w.step();
    back.step();
    assert_eq!(back.state_hash(), w.state_hash(), "lockstep after restore");
}

// ---- live retail values ---------------------------------------------------------------

fn read(vfs: &poz2_vfs::Vfs, path: &str) -> RgdFile {
    RgdFile::parse(&vfs.read(path).unwrap_or_else(|_| panic!("{path}")))
        .unwrap_or_else(|_| panic!("{path}"))
}

fn f(rgd: &RgdFile, path: &[&str]) -> f32 {
    rgd.root
        .get_path(path)
        .and_then(RgdValue::as_f32)
        .unwrap_or_else(|| panic!("{path:?}"))
}

/// First `value` under a modifier table `name` anywhere in `t`.
fn modifier(t: &poz2_rgd::RgdTable, name: &str) -> Option<f32> {
    let key = poz2_rgd::rgd_key_hash(name);
    for e in &t.entries {
        let Some(child) = e.value.as_table() else {
            continue;
        };
        if e.key_hash == key
            && let Some(v) = child.get("value").and_then(RgdValue::as_f32)
        {
            return Some(v);
        }
        if let Some(v) = modifier(child, name) {
            return Some(v);
        }
    }
    None
}

#[test]
fn live_brace_rally_point_crew_repair_and_plane_numbers_match() {
    let Some(vfs) = live_vfs() else {
        eprintln!("no CoH2 install: skipping");
        return;
    };
    let brace = read(
        &vfs,
        "attrib/abilities/british/toggle_ability/brit_emplacement_braced_mp.rgd",
    );
    assert_eq!(
        f(&brace, &["ability_bag", "duration_time"]),
        BRACE_DURATION_SECS
    );
    assert_eq!(
        f(&brace, &["ability_bag", "recharge_time"]),
        BRACE_RECHARGE_SECS
    );
    assert_eq!(
        modifier(&brace.root, "health_maximum_modifier"),
        Some(BRACE_HEALTH_MAX_MULT)
    );
    assert_eq!(
        modifier(&brace.root, "armor_modifier"),
        Some(BRACE_ARMOR_ADD)
    );
    assert_eq!(modifier(&brace.root, "enable_weapon_modifier"), Some(-1.0));

    let rally = read(
        &vfs,
        "attrib/ebps/races/soviet/buildings/defensive_structures/soviet_rally_point_airbourne_mp.rgd",
    );
    assert_eq!(
        f(&rally, &["spawner_ext", "reinforce_radius"]),
        RALLY_POINT_REINFORCE_M
    );
    assert_eq!(f(&rally, &["health_ext", "hitpoints"]), 240.0);
    assert_eq!(f(&rally, &["cost_ext", "time_cost", "time_seconds"]), 90.0);
    let retreat = read(
        &vfs,
        "attrib/abilities/soviet/toggle_ability/airbourne_retreat_point_mp.rgd",
    );
    assert_eq!(
        f(&retreat, &["ability_bag", "initial_delay_time"]),
        RALLY_POINT_RETREAT_DELAY_SECS
    );

    let fp = read(
        &vfs,
        "attrib/ebps/races/aef/buildings/defensive_structures/fighting_position/fighting_position_mp.rgd",
    );
    assert_eq!(
        f(&fp, &["hold_ext", "num_squad_slots"]) as usize,
        FIGHTING_POSITION_SQUAD_SLOTS
    );
    assert_eq!(f(&fp, &["health_ext", "hitpoints"]), 400.0);
    let mg = read(
        &vfs,
        "attrib/upgrade/aef/items/fighting_position_mg_addition_mp.rgd",
    );
    assert_eq!(
        f(&mg, &["upgrade_bag", "time_cost", "cost", "munition"]),
        FIGHTING_POSITION_MG_COST_MUN
    );

    let auto = read(
        &vfs,
        "attrib/abilities/aef/always_on_ability/vehicle_crew_auto_repair.rgd",
    );
    assert_eq!(
        f(
            &auto,
            &[
                "ability_bag",
                "action_list",
                "start_self_actions",
                "target",
                "area_info",
                "radius"
            ]
        ),
        VEHICLE_CREW_AUTO_REPAIR_RADIUS_M
    );
    let repair = read(
        &vfs,
        "attrib/abilities/aef/modal_ability/repair_ability/aef_repair_ability_vehicle_crew_mp.rgd",
    );
    let heal = poz2_rgd::rgd_key_hash("heal_action");
    let mut amounts = Vec::new();
    fn heals(t: &poz2_rgd::RgdTable, key: u32, out: &mut Vec<f32>) {
        for e in &t.entries {
            if let Some(c) = e.value.as_table() {
                if e.key_hash == key
                    && let Some(a) = c.get("amount").and_then(RgdValue::as_f32)
                {
                    out.push(a);
                }
                heals(c, key, out);
            }
        }
    }
    heals(&repair.root, heal, &mut amounts);
    for want in [
        VEHICLE_CREW_REPAIR_HP_PER_MAN_SEC,
        VEHICLE_CREW_VET2_REPAIR_BONUS,
        VEHICLE_CREW_ELITE_REPAIR_BONUS,
    ] {
        assert!(
            amounts.iter().any(|a| (a - want).abs() < 1e-5),
            "heal amount {want} in {amounts:?}"
        );
    }

    let stuka = read(
        &vfs,
        "attrib/ebps/races/german/vehicles/stuka_aircraft/stuka_smoke_bomb_mp.rgd",
    );
    assert_eq!(f(&stuka, &["health_ext", "hitpoints"]), AIRCRAFT_HP);
    let crash = read(
        &vfs,
        "attrib/weapon/axis/explosive_weapons/heavy_artillery/stuka_plane_crash_mp.rgd",
    );
    assert_eq!(
        f(&crash, &["weapon_bag", "damage", "max"]),
        PLANE_CRASH_DAMAGE
    );
    assert_eq!(
        f(
            &crash,
            &["weapon_bag", "area_effect", "area_info", "radius"]
        ),
        PLANE_CRASH_RADIUS_M
    );
}

#[test]
fn live_construction_rates_match_the_table() {
    let Some(vfs) = live_vfs() else {
        eprintln!("no CoH2 install: skipping");
        return;
    };
    for row in RETAIL_CONSTRUCT_RATES {
        let (base, vet) =
            load_retail_construct_rate(&vfs, row.sbps).unwrap_or_else(|| panic!("{}", row.sbps));
        assert_eq!(base, row.base, "{}", row.sbps);
        assert_eq!(vet.len(), row.vet.len(), "{}: {vet:?}", row.sbps);
        for ((r, m), (wr, wm)) in vet.iter().zip(row.vet) {
            assert_eq!(r, wr, "{} rank", row.sbps);
            assert!((m - wm).abs() < 1e-5, "{} x{m} vs {wm}", row.sbps);
        }
    }
}

#[test]
fn live_howitzer_constructions_and_barrages_match() {
    let Some(vfs) = live_vfs() else {
        eprintln!("no CoH2 install: skipping");
        return;
    };
    let db = ArmyStatsDb::load_from_vfs(&vfs);
    for (ebp, mp, fuel, secs) in [
        (
            "m1931_203mm_b-4_howitzer_artillery_commander_mp",
            100.0,
            50.0,
            240.0,
        ),
        ("m1937_152mm_ml_20_artillery_mp", 160.0, 50.0, 240.0),
        ("howitzer_105mm_le_fh18_mp", 160.0, 50.0, 240.0),
        ("okw_howitzer_105mm_le_fh18_mp", 160.0, 50.0, 240.0),
        (RALLY_POINT_EBP, 100.0, 15.0, 90.0),
    ] {
        let row = db
            .retail_constructions
            .iter()
            .find(|r| r.spec.ebp == ebp)
            .unwrap_or_else(|| panic!("{ebp}"));
        assert_eq!(
            (row.spec.cost_mp, row.spec.cost_fuel, row.spec.build_secs),
            (mp, fuel, secs),
            "{ebp}"
        );
    }
    for (sbps, stem, shells, dmg, aoe, rmax, cd) in [
        (
            "m1931_203mm_b-4_howitzer_artillery_commander_mp",
            "b4_203mm_barrage_commander_mp",
            3,
            400.0,
            12.0,
            332.5,
            90.0,
        ),
        (
            "m1937_152mm_ml_20_artillery_mp",
            "ml_20_152mm_barrage_ability_mp",
            9,
            200.0,
            8.0,
            250.0,
            70.0,
        ),
        (
            "howitzer_105mm_le_fh18_artillery_mp",
            "howitzer_105mm_barrage_ability_mp",
            10,
            160.0,
            8.0,
            250.0,
            70.0,
        ),
        (
            "okw_howitzer_105mm_le_fh18_artillery_mp",
            "howitzer_105mm_barrage_ability_mp",
            10,
            160.0,
            8.0,
            250.0,
            70.0,
        ),
    ] {
        let kit = db.squad_kits.get(sbps).unwrap_or_else(|| panic!("{sbps}"));
        let a = kit
            .abilities
            .iter()
            .find(|a| a.stem == stem)
            .unwrap_or_else(|| panic!("{stem}"));
        assert_eq!(
            (
                a.shells,
                a.damage,
                a.aoe_radius,
                a.range_max,
                a.recharge_secs
            ),
            (shells, dmg, aoe, rmax, cd),
            "{sbps}"
        );
        assert!(
            db.retail_unit_blueprint(sbps).is_some(),
            "{sbps} can be fielded"
        );
    }
    // Howitzers (B-4, ML-20, leFH 18) dig light yellow craters; heavy bombs and demo charges dig green.
    use crate::combat::ordnance_classes::OrdnanceClass::{Colossal, HeavyArtillery};
    use crate::indirect::craters::digs_heavy_crater;
    assert!(!digs_heavy_crater(HeavyArtillery, "ML-20 152mm Gun-Howitzer"));
    assert!(!digs_heavy_crater(HeavyArtillery, "leFH 18 105mm Howitzer"));
    assert!(!digs_heavy_crater(Colossal, "B-4 203mm Howitzer"));
    assert!(digs_heavy_crater(Colossal, "Heavy Bombing Run"));
    assert!(digs_heavy_crater(Colossal, "Demolition Charge"));
}

#[test]
fn live_b4_built_from_the_archive_fields_its_live_gun() {
    let Some(vfs) = live_vfs() else {
        eprintln!("no CoH2 install: skipping");
        return;
    };
    let mut w = world_with_db(
        ArmyStatsDb::load_from_vfs(&vfs),
        Faction::Soviet,
        Faction::Wehrmacht,
    );
    unlock(&mut w, 0, "howtizer_203mm");
    let (id, _, paid) = place_retail(
        &mut w,
        0,
        "combat_engineer_squad_mp",
        "m1931_203mm_b-4_howitzer_artillery_commander_mp",
        -40.0,
        30.0,
    );
    assert_eq!(paid, (100.0, 0.0, 50.0));
    finish(&mut w, id, 600.0);
    steps(&mut w, 0.5);
    let gun = w
        .howitzer_sites()
        .first()
        .and_then(|s| s.squad)
        .expect("the live B-4 is fielded");
    assert_eq!(
        w.squads[&gun].retail_squad,
        "m1931_203mm_b-4_howitzer_artillery_commander_mp"
    );
    assert!(w.squad_kit(&w.squads[&gun]).is_some_and(|k| {
        k.abilities
            .iter()
            .any(|a| a.stem == "b4_203mm_barrage_commander_mp")
    }));
}
