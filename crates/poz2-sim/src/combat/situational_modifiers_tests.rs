//! Milestone 86 gates of lane 4: men at work, on the run and in a doorway, wired doors, shells
//! that meet a hedgerow, and the installed game against every table of [`crate::combat::situational_modifiers`].
use crate::base::base_modules::BaseModuleKind as K;
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use crate::movement::infantry_gait_tests::{gap, go, men, set_down, stand, steps, world};
use crate::movement::infantry_way_finding_tests::{bare, put_house};
use crate::*;
use crate::combat::situational_modifiers::{SightWhen, Work};
use crate::pathing::NavAgent;
use poz2_rgd::{RgdTable, RgdValue};
use std::collections::{BTreeMap, BTreeSet};

const SEC: usize = SIM_TICK_HZ as usize;

// ---- helpers -----------------------------------------------------------------------------

/// Retail squad `stem` of `player` at `at`, alone in its own army's world if need be.
fn field(w: &mut SimWorld, player: PlayerId, stem: &str, at: (f32, f32)) -> SquadId {
    let bp = w
        .stats
        .retail_unit_blueprint(stem)
        .unwrap_or_else(|| panic!("{stem}: not fielded"))
        .clone();
    let id = w.spawn_blueprint(player, bp).expect(stem);
    set_down(w, id, at, 0.0);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.retail_squad = stem.to_string();
    id
}

/// A finished stretch of barbed wire with its middle at `at`, lying along x.
fn put_wire(w: &mut SimWorld, at: (f32, f32)) {
    let id = 7000 + w.field_defenses.len() as u32;
    w.field_defenses.push(FieldDefense {
        id,
        owner: 1,
        team: 1,
        faction: Faction::Wehrmacht,
        kind: FieldDefenseKind::BarbedWire,
        x: at.0,
        z: at.1,
        yaw: 0.0,
        hp: 100.0,
        max_hp: 100.0,
        build_progress: 1.0,
        build_time_secs: 10.0,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: BunkerUpgrade::None,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    });
}

/// A house at the origin with a door to the south and one to the north: `(id, the steps before
/// them)`.
fn two_doors(w: &mut SimWorld) -> (u32, Vec<(f32, f32)>) {
    put_house(w, (0.0, 0.0), (5.0, 3.0));
    let b = w.world_buildings.last().unwrap();
    let steps = b.door_approach_points();
    assert_eq!(steps.len(), 2, "a door on each long wall");
    assert!(steps[0].1 * steps[1].1 < 0.0, "{steps:?}");
    (b.id, steps)
}

fn garrison(w: &mut SimWorld, id: SquadId, house: u32) {
    assert!(w.enter_garrison(id, house));
    steps(w, SEC);
    assert_eq!(w.squads[&id].garrisoned_in, Some(house));
}

fn hedge(id: u32, x: f32, z: f32) -> poz2_map::CoverObject {
    poz2_map::CoverObject {
        entity_id: id,
        destructible: true,
        x,
        z,
        half_len: 3.0,
        half_depth: 0.8,
        level: 2,
        crush_tier: poz2_map::CrushTier::Heavy,
        hp: poz2_map::HEDGEROW_HP,
        max_hp: poz2_map::HEDGEROW_HP,
        blocks_infantry: true,
        ..Default::default()
    }
}

/// The test map with a hedgerow from side to side at every `rows`.
fn hedged(rows: &[f32], f0: Faction, f1: Faction) -> SimWorld {
    let mut map = gameplay_tests::test_map(false);
    let mut id = 9000;
    for &z in rows {
        for k in -25..=25 {
            map.cover.objects.push(hedge(id, k as f32 * 5.0, z));
            id += 1;
        }
    }
    let setup = MatchSetup {
        seed: 86,
        players: vec![(0, f0), (1, f1)],
    };
    let mut w = SimWorld::from_map_with_setup(map, ArmyStatsDb::defaults(), &setup);
    for p in &mut w.players {
        p.popcap_max = 500;
    }
    w.step();
    w
}

fn hedges_at(w: &SimWorld, z: f32) -> usize {
    let row = |o: &&poz2_map::CoverObject| o.is_heavy_hedgerow() && (o.z - z).abs() < 0.1;
    w.map.cover.objects.iter().filter(row).count()
}

// ---- men at work --------------------------------------------------------------------------

/// Everybody who builds is twice as easy to hit, or takes twice the damage: the sappers and the
/// line infantry too.
#[test]
fn bug623_whoever_builds_is_exposed() {
    for (army, stem, kind, want) in [
        (
            Faction::British,
            "tommy_squad_mp",
            FieldDefenseKind::SlitTrench,
            (2.0, 1.0),
        ),
        (
            Faction::Wehrmacht,
            "grenadier_squad_mp",
            FieldDefenseKind::Bunker,
            (2.0, 1.0),
        ),
        (
            Faction::Soviet,
            "conscript_squad_mp",
            FieldDefenseKind::Sandbags,
            (2.0, 1.0),
        ),
        (
            Faction::Wehrmacht,
            "pioneer_squad_mp",
            FieldDefenseKind::BarbedWire,
            (2.0, 1.0),
        ),
        (
            Faction::Soviet,
            "combat_engineer_squad_mp",
            FieldDefenseKind::BarbedWire,
            (1.0, 2.0),
        ),
    ] {
        let foe = if army == Faction::Wehrmacht {
            Faction::Soviet
        } else {
            Faction::Wehrmacht
        };
        let mut w = world(army, foe);
        w.points.clear();
        let id = field(&mut w, 0, stem, (0.0, 0.0));
        let idle = w.squads[&id].vet_mods();
        let order = if kind == FieldDefenseKind::Bunker {
            SimCommand::BuildRetailConstruction {
                squad_id: id,
                ebp: "bunker_mp".into(),
                x: 0.0,
                z: 6.0,
                yaw: 0.0,
            }
        } else {
            SimCommand::BuildFieldDefense {
                squad_id: id,
                kind,
                x: 0.0,
                z: 4.0,
                yaw: 0.0,
            }
        };
        w.apply_commands(0, &[order]);
        let mut worked = 0;
        for _ in 0..90 * SEC {
            w.step();
            let sq = &w.squads[&id];
            let v = sq.vet_mods();
            if sq.m86.work == Some(Work::Build) {
                worked += 1;
                let got = (
                    v.received_accuracy_mult / idle.received_accuracy_mult,
                    v.received_damage_mult / idle.received_damage_mult,
                );
                assert!(
                    (got.0 - want.0).abs() < 1e-3 && (got.1 - want.1).abs() < 1e-3,
                    "{stem} building: {got:?}"
                );
                assert!(!sq.m86.hands_full(), "{stem} may fire while it builds");
            } else if worked > 0 {
                assert!((v.received_accuracy_mult - idle.received_accuracy_mult).abs() < 1e-3);
                break;
            }
        }
        assert!(
            worked > 2,
            "{stem} never built: {:?}, {:?}",
            w.squads[&id].order,
            w.field_defenses
        );
    }
}

/// A squad that repairs takes three times the hits and the damage, and does not shoot.
#[test]
fn bug624_whoever_repairs_is_exposed_and_holds_his_fire() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let tank = stand(&mut w, 0, SquadRole::LightTank, (0.0, 0.0), 0.0);
    let break_down = |w: &mut SimWorld| {
        let t = w.squads.get_mut(&tank).unwrap();
        (t.model_hps, t.current_model_hp) = (vec![60.0], 60.0);
    };
    break_down(&mut w);
    w.squads.get_mut(&tank).unwrap().hold_fire = true;
    let crew = field(&mut w, 0, "pioneer_squad_mp", (4.5, 0.0));
    let idle = w.squads[&crew].vet_mods();
    let order = SimCommand::RepairVehicle {
        squad_id: crew,
        target_squad_id: tank,
    };
    w.apply_commands(0, &[order]);
    let mut t = 0;
    while w.squads[&crew].m86.work != Some(Work::Repair) {
        w.step();
        t += 1;
        assert!(t < 20 * SEC, "it never set to work");
    }
    let sq = &w.squads[&crew];
    let v = sq.vet_mods();
    assert!((v.received_accuracy_mult / idle.received_accuracy_mult - 3.0).abs() < 1e-3);
    assert!((v.received_damage_mult / idle.received_damage_mult - 3.0).abs() < 1e-3);
    assert!(sq.m86.hands_full());

    // A hit of ten takes thirty off them, through whatever way it comes.
    let hp = |w: &SimWorld| w.squads[&crew].model_hps.iter().sum::<f32>();
    let source = DamageSource::from_squad(&w.squads[&tank]);
    let was = hp(&w);
    w.hurt_and_record(crew, 10.0, &source);
    let working = was - hp(&w);
    let mut calm = w.clone();
    calm.squads.get_mut(&crew).unwrap().m86 = crate::combat::situational_modifiers::StateMods::default();
    let was = hp(&calm);
    calm.hurt_and_record(crew, 10.0, &source);
    let idle_loss = was - hp(&calm);
    assert!(
        (working / idle_loss - 3.0).abs() < 0.01,
        "{working} against {idle_loss}"
    );

    // An enemy in front of them: no shot until the work is over.
    let foe = stand(&mut w, 1, SquadRole::LineInfantry, (18.0, 0.0), 0.0);
    w.squads.get_mut(&foe).unwrap().hold_fire = true;
    let (mut shots_working, mut shots_after) = (0, 0);
    for t in 0..24 * SEC {
        if t == 12 * SEC {
            w.apply_commands(0, &[SimCommand::Stop { squad_id: crew }]);
        }
        w.squads.get_mut(&foe).unwrap().model_hps = vec![80.0; 6];
        w.squads.get_mut(&foe).unwrap().models = 6;
        break_down(&mut w);
        w.step();
        let c = &w.squads[&crew];
        let shot = c.last_combat_tick == Some(w.tick) || c.last_combat_tick == Some(w.tick - 1);
        if c.m86.hands_full() {
            shots_working += u32::from(shot);
        } else if t > 12 * SEC {
            shots_after += u32::from(shot);
        }
    }
    assert_eq!(shots_working, 0, "it fired while it repaired");
    assert!(shots_after > 0, "it fires again once it stops");
}

/// Combat Engineers and Pioneers mend in safety from veterancy 3, Sturmpioneers from 5; nobody
/// else ever does.
#[test]
fn bug624_veteran_engineers_repair_in_safety() {
    for (stem, vet, safe) in [
        ("pioneer_squad_mp", 2, false),
        ("pioneer_squad_mp", 3, true),
        ("combat_engineer_squad_mp", 3, true),
        ("assault_pioneer_squad_mp", 3, false),
        ("assault_pioneer_squad_mp", 5, true),
        ("rear_echelon_squad_mp", 3, false),
        ("sapper_squad_mp", 3, false),
    ] {
        let got = crate::combat::situational_modifiers::repair_received(stem, vet);
        assert_eq!(got == (1.0, 1.0), safe, "{stem} at {vet}: {got:?}");
    }
}

// ---- on the run ---------------------------------------------------------------------------

#[test]
fn bug625_gun_crews_and_mortars_run_less_safely() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    for (stem, want) in [
        ("conscript_squad_mp", 0.4),
        ("m1942_zis-3_76mm_at_gun_squad_mp", 0.5),
    ] {
        let id = field(&mut w, 0, stem, (0.0, 0.0));
        let got = crate::combat::situational_modifiers::retreat_received_accuracy(&w.squads[&id]);
        assert!((got - want).abs() < 1e-6, "{stem}: {got}");
    }
    let sniper = field(&mut w, 0, "sniper_team_mp", (0.0, 0.0));
    let prey = field(&mut w, 1, "grenadier_squad_mp", (0.0, 20.0));
    let at = |w: &SimWorld| crate::combat::situational_modifiers::accuracy_against(&w.squads[&sniper], &w.squads[&prey]);
    assert_eq!(at(&w), 1.0);
    w.squads.get_mut(&prey).unwrap().retreating = true;
    assert_eq!(at(&w), 0.6);
}

// ---- passives -----------------------------------------------------------------------------

#[test]
fn bug626_passives_of_men_and_hulls() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    w.points.clear();
    let mods = |w: &SimWorld, id: SquadId| w.squads[&id].m86;

    let pak = field(&mut w, 0, "pak40_75mm_at_gun_squad_mp", (-60.0, 0.0));
    let osts = field(&mut w, 0, "ostruppen_squad_mp", (-40.0, 0.0));
    let pzg = field(&mut w, 0, "panzer_grenadier_squad_mp", (40.0, 0.0));
    w.step();
    assert!((mods(&w, pak).received_accuracy - 1.1).abs() < 1e-6);
    assert!((mods(&w, osts).accuracy - 0.5).abs() < 1e-6);

    // Panzergrenadiers beside a tank of their own, from veterancy 1.
    let tank = stand(&mut w, 0, SquadRole::LightTank, (50.0, 0.0), 0.0);
    w.step();
    assert_eq!(mods(&w, pzg).received_accuracy, 1.0);
    w.squads.get_mut(&pzg).unwrap().vet_level = 1;
    w.step();
    assert!((mods(&w, pzg).received_accuracy - 0.9).abs() < 1e-6);
    assert!((mods(&w, pzg).speed_mult - 1.2).abs() < 1e-6);
    set_down(&mut w, tank, (100.0, 0.0), 0.0);
    w.step();
    assert_eq!(mods(&w, pzg).speed_mult, 1.0);

    // A paratrooper of veterancy 2 mends out of combat, one of veterancy 1 does not.
    let mut w = world(Faction::UsForces, Faction::Wehrmacht);
    let paras = field(&mut w, 0, "paratrooper_squad_mp", (0.0, 0.0));
    let hurt = |w: &mut SimWorld, vet: u8| {
        let sq = w.squads.get_mut(&paras).unwrap();
        sq.vet_level = vet;
        sq.last_combat_tick = None;
        sq.model_hps[0] = 20.0;
        steps(w, 10 * SEC);
        w.squads[&paras].model_hps[0]
    };
    assert_eq!(hurt(&mut w, 1), 20.0);
    let hp = hurt(&mut w, 2);
    assert!(hp > 21.0, "{hp}");
}

/// A tank that drives scatters its shells twice as wide.
#[test]
fn bug627_tanks_on_the_move_shoot_wide() {
    let mut w = world(Faction::Wehrmacht, Faction::UsForces);
    for (player, stem, vet, want) in [
        (0, "panzer_iv_squad_mp", 0, 2.0),
        (1, "m4a3_sherman_squad_mp", 0, 1.5),
        (1, "m10_tank_destroyer_squad_mp", 0, 2.0),
        (1, "m10_tank_destroyer_squad_mp", 2, 1.0),
        (0, "grenadier_squad_mp", 0, 1.0),
    ] {
        let id = field(&mut w, player, stem, (0.0, 0.0));
        w.squads.get_mut(&id).unwrap().vet_level = vet;
        assert_eq!(
            crate::combat::situational_modifiers::moving_scatter(&w.squads[&id]),
            want,
            "{stem} at veterancy {vet}"
        );
    }
    assert_eq!(crate::combat::situational_modifiers::widen((1.0, 1.0), (2.0, 0.0), 2.0), (3.0, -1.0));
}

#[test]
fn bug628_british_emplacements_take_double_damage() {
    let mut w = world(Faction::Wehrmacht, Faction::British);
    let mut loss = |kind| {
        put_wire(&mut w, (0.0, 0.0));
        let d = w.field_defenses.last_mut().unwrap();
        (d.kind, d.hp, d.max_hp) = (kind, 700.0, 700.0);
        let id = d.id;
        w.damage_field_defense(id, 50.0);
        let hp = w.field_defenses.iter().find(|d| d.id == id).unwrap().hp;
        700.0 - hp
    };
    let plain = loss(FieldDefenseKind::Sandbags);
    for kind in [
        FieldDefenseKind::MortarPit,
        FieldDefenseKind::Bofors,
        FieldDefenseKind::SeventeenPounder,
    ] {
        let got = loss(kind);
        assert!((got - 2.0 * plain).abs() < 0.01, "{kind:?}: {got}");
    }
}

/// The US ambulance takes four fifths of the damage in a base of its own team, an ally's
/// included, and all of it anywhere else, the enemy's base too.
#[test]
fn bug638_the_ambulance_is_fortified_at_home() {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 86,
            players: vec![
                (0, Faction::UsForces),
                (0, Faction::British),
                (1, Faction::Wehrmacht),
            ],
        },
    );
    // Four strips: the bases of the three, the ally's beside ours, and the front.
    let (pw, ph) = (w.playable_width, w.playable_height);
    std::sync::Arc::make_mut(&mut w.map).territory = Some(poz2_map::TerritoryGrid {
        width: 4,
        height: 1,
        sectors: vec![1, 2, 3, 4],
    });
    let middle = |strip: f32| ((strip - 1.5) * pw / 4.0, 0.0);
    for (p, strip) in [(0, 0.0), (1, 1.0), (2, 3.0)] {
        (w.players[p].hq_x, w.players[p].hq_z) = middle(strip);
    }
    let sector = |w: &SimWorld, at: (f32, f32)| {
        let t = w.map.territory.as_ref().unwrap();
        t.sector_at_world(at.0, at.1, pw, ph)
    };
    let mut loss = |stem: &str, strip: f32| {
        let at = middle(strip);
        assert_eq!(sector(&w, at), strip as u8 + 1);
        let id = field(&mut w, 0, stem, at);
        // One tick of the modifiers alone: nobody drives or shoots.
        w.step_m86();
        let hp = |w: &SimWorld| w.squads[&id].model_hps.iter().sum::<f32>();
        let was = hp(&w);
        let source = DamageSource::from_squad(&w.squads[&id]);
        w.apply_aoe_blast_hit(
            at.0,
            at.1,
            3.0,
            40.0,
            0.0,
            Some(&source),
            0.0,
            grenade_profile(),
            None,
        );
        let lost = was - hp(&w);
        w.squads.remove(&id);
        assert!(lost > 0.0 && lost < was, "{stem} lost {lost} of {was}");
        lost
    };
    let ambulance = crate::combat::situational_modifiers::FORTIFIED_AT_HOME.0;
    let front = loss(ambulance, 2.0);
    for (strip, want) in [(0.0, 0.8), (1.0, 0.8), (3.0, 1.0)] {
        let got = loss(ambulance, strip) / front;
        assert!(close(got, want), "strip {strip}: x{got}");
    }
    let truck = "dodge_wc51_50cal_squad_mp";
    assert!(
        close(loss(truck, 0.0), loss(truck, 2.0)),
        "only the ambulance"
    );
}

/// Officers and pathfinders see farther than their men, a Panther of veterancy 5 once it has
/// stood still for five seconds.
#[test]
fn bug633_some_squads_see_farther() {
    let mut w = world(Faction::Okw, Faction::UsForces);
    let scout = field(&mut w, 1, "pathfinder_squad_mp", (60.0, 0.0));
    let panther = field(&mut w, 0, "panther_ausf_g_squad_mp", (0.0, 0.0));
    w.squads.get_mut(&panther).unwrap().vet_level = 5;
    let far = |w: &SimWorld, id: SquadId| {
        let sq = &w.squads[&id];
        w.effective_sight_radius(sq) - sq.vision_radius
    };
    w.step();
    assert!((far(&w, scout) - 5.0).abs() < 1e-4);
    assert_eq!(far(&w, panther), 0.0);
    steps(&mut w, 6 * SEC);
    assert!((far(&w, panther) - 7.0).abs() < 1e-4);
    go(&mut w, panther, 0.0, 40.0, None);
    steps(&mut w, SEC);
    assert_eq!(far(&w, panther), 0.0);
}

/// The armed WC51 takes ground on its own, the scout car once it has veterancy 2.
#[test]
fn bug634_scout_cars_capture() {
    let mut w = world(Faction::UsForces, Faction::Soviet);
    let dodge = field(&mut w, 0, "dodge_wc51_50cal_squad_mp", (0.0, 0.0));
    let scout = field(&mut w, 1, "m3a1_scout_car_squad_mp", (60.0, 0.0));
    assert!(squad_capture_eligible(&w.squads[&dodge], &w.squads));
    assert!(!squad_capture_eligible(&w.squads[&scout], &w.squads));
    w.squads.get_mut(&scout).unwrap().vet_level = 2;
    assert!(squad_capture_eligible(&w.squads[&scout], &w.squads));
}

// ---- doors --------------------------------------------------------------------------------

/// A squad ordered out stands shoulder to shoulder in the doorway until its last man is out,
/// and a grenade timed for the door catches all of it.
#[test]
fn bug629_a_squad_bunches_up_at_the_door() {
    let mut w = bare(None);
    let (house, _) = two_doors(&mut w);
    let id = field(&mut w, 1, "grenadier_squad_mp", (0.0, 12.0));
    garrison(&mut w, id, house);
    let n = w.squads[&id].models;
    go(&mut w, id, 0.0, 40.0, None);
    let door = (w.squads[&id].x, w.squads[&id].z);
    let mut held = 0;
    while w.is_leaving_house(id) {
        for (i, m) in men(&w, id).iter().enumerate() {
            let far = gap(*m, door);
            assert!(far < 0.6, "man {i} is {far:.2} m from the door");
        }
        held += 1;
        w.step();
        assert!(held < 60);
    }
    let want = crate::garrison::house_doors::DOOR_UNLOAD_SECS * (n - 1) as f32;
    let took = held as f32 * SIM_DT;
    assert!((took - want).abs() < 0.26, "{took} s against {want} s");
    steps(&mut w, 8 * SEC);
    assert!(
        gap((w.squads[&id].x, w.squads[&id].z), door) > 8.0,
        "then it walks"
    );

    // The same grenade on the squad in the doorway and on it at ease in the open.
    let losses = |at_the_door: bool| {
        let mut w = bare(None);
        let (house, _) = two_doors(&mut w);
        let id = field(&mut w, 1, "grenadier_squad_mp", (30.0, 12.0));
        if at_the_door {
            garrison(&mut w, id, house);
            go(&mut w, id, 0.0, 40.0, None);
        } else {
            steps(&mut w, 2 * SEC);
        }
        let hp = |w: &SimWorld| {
            w.squads
                .get(&id)
                .map_or(0.0, |s| s.model_hps.iter().sum::<f32>())
        };
        let was = hp(&w);
        let (x, z) = (w.squads[&id].x, w.squads[&id].z);
        let source = DamageSource::from_squad(&w.squads[&id]);
        w.blast_and_record(id, x, z, 3.0, 80.0, &grenade_profile(), &source);
        was - hp(&w)
    };
    let (door, open) = (losses(true), losses(false));
    assert!(door > 1.2 * open, "{door} at the door, {open} in the open");
}

fn grenade_profile() -> crate::stats::AoeProfile {
    ArmyStatsDb::defaults()
        .retail_unit_blueprint("pak40_75mm_at_gun_squad_mp")
        .unwrap()
        .weapon
        .aoe
}

/// Barbed wire over a door shuts it: the squad takes the other one, and with both wired it
/// stays in the house, retreat or no retreat, until a wire is gone.
#[test]
fn bug630_nobody_leaves_by_a_wired_door() {
    for (wired, open) in [(0, 1), (1, 0)] {
        let mut w = bare(None);
        let (house, doors) = two_doors(&mut w);
        put_wire(&mut w, doors[wired]);
        let id = field(&mut w, 1, "grenadier_squad_mp", (20.0, 0.0));
        garrison(&mut w, id, house);
        // Its goal lies beyond the wired door.
        go(&mut w, id, 0.0, doors[wired].1.signum() * 30.0, None);
        let sq = &w.squads[&id];
        assert_eq!(sq.garrisoned_in, None);
        assert!(
            gap((sq.x, sq.z), doors[open]) < 2.0,
            "came out at ({:.1}, {:.1})",
            sq.x,
            sq.z
        );
    }

    let mut w = bare(None);
    let (house, doors) = two_doors(&mut w);
    for d in &doors {
        put_wire(&mut w, *d);
    }
    let id = field(&mut w, 1, "grenadier_squad_mp", (20.0, 0.0));
    garrison(&mut w, id, house);
    assert!(w.house_wired_shut(house));
    for order in [
        SimCommand::Ungarrison { squad_id: id },
        SimCommand::Move {
            squad_id: id,
            x: 0.0,
            z: 40.0,
            facing: None,
        },
        SimCommand::Retreat { squad_id: id },
    ] {
        w.apply_commands(1, std::slice::from_ref(&order));
        steps(&mut w, 3 * SEC);
        let sq = &w.squads[&id];
        assert_eq!(sq.garrisoned_in, Some(house), "{order:?}");
        assert!(!sq.retreating, "{order:?}");
        assert!(gap((sq.x, sq.z), (0.0, 0.0)) < 0.1, "{order:?}");
        assert_eq!(w.world_buildings.last().unwrap().occupant, Some(id));
    }
    w.field_defenses.last_mut().unwrap().destroyed = true;
    w.apply_commands(1, &[SimCommand::Ungarrison { squad_id: id }]);
    assert_eq!(w.squads[&id].garrisoned_in, None);
}

/// Commandos step out of the door nearest the click that is not wired; in a house wired shut
/// they are trapped.
#[test]
fn bug630_wire_shuts_the_commandos_in() {
    let base = || {
        let mut w = world(Faction::British, Faction::Wehrmacht);
        w.points.clear();
        let house = two_doors(&mut w);
        (w, house)
    };
    let call = |w: &mut SimWorld| {
        w.deploy_commandos(0, None, 0.0, 10.0, "DEPLOYED")
            .expect("commandos")
    };
    let (mut w, (house, doors)) = base();
    let (north, south) = if doors[0].1 > 0.0 { (0, 1) } else { (1, 0) };
    let id = call(&mut w);
    let at = |w: &SimWorld| (w.squads[&id].x, w.squads[&id].z);
    assert!(gap(at(&w), doors[north]) < 1.5, "{:?}", at(&w));
    let door = at(&w);
    let mut out = 1;
    while w.is_leaving_house(id) {
        for m in men(&w, id) {
            assert!(gap(m, door) < 0.6, "{out} men in one doorway");
        }
        out = out.max(w.squads[&id].models);
        w.step();
    }
    steps(&mut w, 2);
    assert!(out >= 2 && w.squads[&id].models == 3, "{out} men");

    let (mut w, _) = base();
    put_wire(&mut w, doors[north]);
    let id = call(&mut w);
    let sq = &w.squads[&id];
    assert!(gap((sq.x, sq.z), doors[south]) < 1.5);

    let (mut w, _) = base();
    for d in &doors {
        put_wire(&mut w, *d);
    }
    let id = call(&mut w);
    assert_eq!(w.squads[&id].garrisoned_in, Some(house));
    assert_eq!(w.squads[&id].models, 3);
    go(&mut w, id, 0.0, 40.0, None);
    steps(&mut w, 4 * SEC);
    assert_eq!(w.squads[&id].garrisoned_in, Some(house), "trapped");
}

// ---- attack ground ------------------------------------------------------------------------

fn shell(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    let owner = w.squads[&id].owner;
    let order = SimCommand::AttackGround { squad_id: id, x, z };
    w.apply_commands(owner, &[order]);
}

/// Shells at the ground beyond a hedgerow burst on the hedgerow, and three of an AT gun open
/// it: anti-tank guns, tanks and assault guns alike. The next row falls after it.
#[test]
fn bug631_guns_shell_a_way_through_hedgerows() {
    for (army, stem) in [
        (Faction::Wehrmacht, "pak40_75mm_at_gun_squad_mp"),
        (Faction::Soviet, "m1942_zis-3_76mm_at_gun_squad_mp"),
        (Faction::UsForces, "m1_57mm_at_gun_squad_mp"),
        (Faction::British, "brit_6_pounder_at_gun_squad_mp"),
        (
            Faction::Okw,
            "raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp",
        ),
        (Faction::Wehrmacht, "stug_iii_squad_mp"),
        (Faction::Soviet, "su-85_mp"),
    ] {
        let foe = if matches!(army, Faction::Wehrmacht | Faction::Okw) {
            Faction::Soviet
        } else {
            Faction::Wehrmacht
        };
        let mut w = hedged(&[20.0, 32.0], army, foe);
        let id = field(&mut w, 0, stem, (0.0, 0.0));
        let (near, next) = (hedges_at(&w, 20.0), hedges_at(&w, 32.0));
        shell(&mut w, id, 0.0, 38.0);
        let mut shells = 0;
        for _ in 0..90 * SEC {
            w.step();
            shells += w
                .last_shots
                .iter()
                .filter(|s| gap(s.from, (0.0, 0.0)) < 3.0)
                .count();
            if hedges_at(&w, 20.0) < near {
                break;
            }
            assert_eq!(hedges_at(&w, 32.0), next, "{stem} shot through the hedge");
        }
        assert!(hedges_at(&w, 20.0) < near, "{stem}: {shells} shells");
        assert!((2..=6).contains(&shells), "{stem}: {shells} shells");
        assert!(!w.nav.is_blocked_world_for(0.0, 20.0, NavAgent::Infantry));
        assert!(!w.nav.is_blocked_world_for(0.0, 20.0, NavAgent::Tracked));
        steps(&mut w, 90 * SEC);
        assert!(hedges_at(&w, 32.0) < next, "{stem}: the next row");
    }
}

/// The PaK 43 shoots through hedgerows and a mortar over them, as they always did.
#[test]
fn bug631_some_shells_do_not_stop_at_a_hedge() {
    let mut w = hedged(&[20.0], Faction::Wehrmacht, Faction::Soviet);
    let burst = |w: &SimWorld, id: SquadId| w.hedgerow_burst(&w.squads[&id], 0.0, 40.0);
    let pak = field(&mut w, 0, "pak40_75mm_at_gun_squad_mp", (0.0, 0.0));
    let (x, z) = burst(&w, pak).expect("the hedge stops it");
    assert!(x.abs() < 0.01 && (z - 20.0).abs() < 0.01, "({x}, {z})");
    let mortar = stand(&mut w, 0, SquadRole::Mortar, (0.0, 0.0), 0.0);
    assert_eq!(burst(&w, mortar), None);
    let eighty_eight = field(&mut w, 0, "pak43_88mm_at_gun_squad_mp", (0.0, 0.0));
    assert_eq!(burst(&w, eighty_eight), None);
}

/// Attack Ground beyond the gun's range takes the crew there first; it used to hit at any
/// distance.
#[test]
fn bug631_attack_ground_keeps_to_the_range() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    w.points.clear();
    for stem in ["pak40_75mm_at_gun_squad_mp", "panzer_iv_squad_mp"] {
        let id = field(&mut w, 0, stem, (0.0, -45.0));
        let range = attack_ground_range(&w.squads[&id]);
        let aim = (0.0, -45.0 + range + 15.0);
        shell(&mut w, id, aim.0, aim.1);
        let mut first = None;
        for _ in 0..90 * SEC {
            w.step();
            let sq = &w.squads[&id];
            if w.last_shots.iter().any(|s| gap(s.to, aim) < 0.5) {
                first = Some(gap((sq.x, sq.z), aim));
                break;
            }
        }
        let far = first.unwrap_or_else(|| panic!("{stem} never fired"));
        assert!(
            far <= range + 1.0,
            "{stem} fired from {far:.1} m of {range}"
        );
        assert!(far > range - 6.0, "{stem} went to {far:.1} m of {range}");
        w.squads.remove(&id);
    }
}

/// The hedgerows of Red Ball Express, with the installed game's guns.
#[test]
fn live_bug631_an_at_gun_breaches_red_ball_express() {
    let Some(l) = live() else {
        return;
    };
    let map = ScenarioMap::load_from_vfs(&l.vfs, "8p_redball_express/8p_redball_express");
    let Ok(map) = map else {
        return;
    };
    let setup = MatchSetup {
        seed: 86,
        players: vec![(0, Faction::UsForces), (1, Faction::Wehrmacht)],
    };
    let mut base = SimWorld::from_map_with_setup(map, l.db.clone(), &setup);
    base.players[0].popcap_max = 500;
    base.players[1].popcap_max = 500;
    // A row with room for a gun fifteen metres before it, and no other hedge between.
    let spot = base
        .map
        .cover
        .objects
        .iter()
        .filter(|o| o.is_heavy_hedgerow())
        .find_map(|o| {
            let at = |d: f32| (o.x - o.normal_x * d, o.z - o.normal_z * d);
            let (gun, beyond) = (at(15.0), at(-8.0));
            let clear = (4..=15).all(|k| {
                let p = at(k as f32);
                !base.nav.is_blocked_world_for(p.0, p.1, NavAgent::Tracked)
            });
            let near =
                o.x.abs() < base.playable_width * 0.3 && o.z.abs() < base.playable_height * 0.3;
            let first = base.first_hedgerow_crossed(gun.0, gun.1, beyond.0, beyond.1)?;
            (near && clear && gap(first, (o.x, o.z)) < 0.5).then_some((o.entity_id, gun, beyond))
        });
    let (hedge, gun, beyond) = spot.expect("a hedgerow of Red Ball Express");
    for (player, stem) in [
        (0, "m1_57mm_at_gun_squad_mp"),
        (1, "pak40_75mm_at_gun_squad_mp"),
    ] {
        let mut w = base.clone();
        w.squads.clear();
        let id = field(&mut w, player, stem, gun);
        shell(&mut w, id, beyond.0, beyond.1);
        let stands = |w: &SimWorld| w.map.cover.objects.iter().any(|o| o.entity_id == hedge);
        let mut t = 0;
        while stands(&w) && t < 60 * SEC {
            w.step();
            t += 1;
        }
        assert!(!stands(&w), "{stem} left hedge {hedge} standing");
    }
}

// ---- hand-offs of M85 ---------------------------------------------------------------------

/// `flight_ext/speed` is in km/h: bombs come down after the delay and the time the aircraft
/// needs for its run in at that speed; guns and rockets open up as the run in starts (PT-24).
#[test]
fn bug635_air_strikes_come_in_at_the_aircrafts_speed() {
    for s in crate::commanders::directional_air_strikes::DIRECTIONAL_AIR_STRIKES {
        let run_in = s.approach_distance_m / (s.speed / 3.6);
        let want = s.delay_secs + if s.drops_bombs() { run_in } else { 0.0 };
        let got = s.first_impact_secs();
        assert!((got - want).abs() < 0.01, "{}: {got} s", s.ability);
    }
    // The Stuka's anti-tank strafe: first 37 mm rounds 3.5 s after the call, last by 8 s.
    let at = crate::commanders::directional_air_strikes::directional_air_strike(
        "stuka_aerial_superiority_close_air_support",
    )
    .unwrap();
    assert!(!at.drops_bombs());
    assert_eq!(at.first_impact_secs(), 3.5);
    assert!(at.first_impact_secs() + at.attack_time_secs < 8.0);
}

/// British command posts and weapon racks are solid from the moment they are begun.
#[test]
fn bug632_nobody_walks_through_a_site() {
    let mut w = world(Faction::British, Faction::Wehrmacht);
    w.players[0].resources.manpower = 5000.0;
    let shut = |w: &SimWorld, k: K| {
        let m = w.base_modules.iter().find(|m| m.owner == 0 && m.kind == k);
        let m = m.unwrap();
        w.nav.is_blocked_world(m.x, m.z)
    };
    assert!(!shut(&w, K::BritishPlatoonPost), "a pad is open ground");
    let order = SimCommand::ResearchUpgrade {
        upgrade: TechUpgrade::BritishPlatoonPost,
    };
    w.apply_commands(0, &[order]);
    steps(&mut w, 2);
    let m = w
        .base_modules
        .iter()
        .find(|m| m.owner == 0 && m.kind == K::BritishPlatoonPost)
        .unwrap()
        .clone();
    assert_eq!(m.state, base::base_modules::BaseModuleState::Constructing);
    assert!(shut(&w, K::BritishPlatoonPost), "the site is solid");
    // A squad sent across goes round.
    let front = w.base_front(0);
    let side = |d: f32| {
        let (dx, dz) = formation::rotate_local((d, 0.0), front);
        (m.x + dx, m.z + dz)
    };
    let walls = SimWorld::m85_post_discs(m.kind, (m.x, m.z), front);
    let id = stand(&mut w, 0, SquadRole::LineInfantry, side(14.0), front);
    let to = side(-14.0);
    go(&mut w, id, to.0, to.1, None);
    for _ in 0..15 * SEC {
        w.step();
        for p in men(&w, id) {
            for d in &walls {
                let deep = d.2 - gap(p, (d.0, d.1));
                assert!(deep < 0.3, "a man {deep:.1} m inside the site");
            }
        }
    }
    steps(&mut w, 120 * SEC);
    assert!(shut(&w, K::BritishPlatoonPost), "and so is the post");

    let mut w = world(Faction::UsForces, Faction::Wehrmacht);
    let rack = w.usf_weapon_rack(0).expect("rack pad");
    assert!(!w.nav.is_blocked_world(rack.x, rack.z));
    w.players[0]
        .faction_techs
        .insert(FactionTech::UsfWeaponRacks);
    steps(&mut w, 2);
    assert!(w.nav.is_blocked_world(rack.x, rack.z), "the rack is solid");
}

/// A vehicle meets the hull that lies there, not a Sherman's: it stops farther from a
/// Jagdtiger's and nearer to a Kübelwagen's.
#[test]
fn bug636_vehicles_meet_the_real_hull_of_a_wreck() {
    let hull = |stem: &str| TankWreck {
        id: 9400,
        faction: Faction::Wehrmacht,
        role: SquadRole::LightTank,
        display_name: stem.to_string(),
        x: 0.0,
        z: 0.0,
        yaw: 0.0,
        retail_squad: stem.to_string(),
    };
    let size = |stem: &str| {
        let b = crate::vehicles::vehicle_crush::wreck_box(&hull(stem));
        assert_eq!(
            (b.half_len, b.half_width),
            crate::vehicles::tank_hulls::wreck_hull_half_extents(&hull(stem))
        );
        (b.half_len, b.half_width)
    };
    let (kubel, sherman, elefant) = (
        size("kubelwagen_squad_mp"),
        size("m4a3_sherman_squad_mp"),
        size("elefant_tank_destroyer_squad_mp"),
    );
    assert!(kubel.0 < sherman.0 && kubel.1 < sherman.1, "{kubel:?}");
    assert!(
        elefant.0 > sherman.0 && elefant.1 > sherman.1,
        "{elefant:?}"
    );
}

// ---- state --------------------------------------------------------------------------------

/// A save in the middle of all this carries on the same.
#[test]
fn m86_state_survives_a_save() {
    let mut w = bare(None);
    let (house, _) = two_doors(&mut w);
    let id = field(&mut w, 1, "grenadier_squad_mp", (0.0, 12.0));
    garrison(&mut w, id, house);
    go(&mut w, id, 0.0, 40.0, None);
    w.step();
    assert!(w.is_leaving_house(id));
    let json = serde_json::to_string(&w.m86).unwrap();
    let back: crate::combat::situational_modifiers::M86State = serde_json::from_str(&json).unwrap();
    assert_eq!(back, w.m86);
    let json = serde_json::to_string(&w.squads[&id].m86).unwrap();
    let back: crate::combat::situational_modifiers::StateMods = serde_json::from_str(&json).unwrap();
    assert_eq!(back, w.squads[&id].m86);
}

// ---- the installed game -------------------------------------------------------------------

fn weapon_range(l: &Live, stem: &str) -> Option<(f32, f32)> {
    let w = l.rgd(l.weapons.get(stem)?);
    let bag = w.root.get("weapon_bag").and_then(RgdValue::as_table)?;
    let at = |k: &str| num(bag, &["range", k]);
    Some((at("min"), at("max")))
}

fn num(t: &RgdTable, path: &[&str]) -> f32 {
    t.get_path(path).and_then(RgdValue::as_f32).unwrap_or(0.0)
}

/// One modifier of a blueprint: `(name, value, what the actions round it ask for)`.
#[derive(Debug, Clone)]
struct Modifier {
    name: String,
    value: f32,
    gate: BTreeSet<String>,
}

/// The last word of a blueprint path: `modifiers\\x.lua` is `x`.
fn word(s: &str) -> &str {
    let s = s.rsplit(['\\', '/']).next().unwrap_or(s);
    s.trim_end_matches(".lua")
}

/// Every word of a requirement, veterancy as `vet3`.
fn words(t: &RgdTable, out: &mut BTreeSet<String>) {
    if let Some(vet) = t.get("veterancy_rank").and_then(RgdValue::as_f32) {
        out.insert(format!("vet{vet}"));
    }
    if t.get("not_moving").and_then(RgdValue::as_bool) == Some(true) {
        out.insert("not_moving".into());
    }
    for e in &t.entries {
        match &e.value {
            RgdValue::String(s) | RgdValue::WString(s) if !s.is_empty() => {
                out.insert(word(s).to_string());
            }
            RgdValue::Table(c) | RgdValue::List(c) => words(c, out),
            _ => {}
        }
    }
}

/// Every modifier below `t`, whatever actions and requirements it hangs in.
fn modifiers(t: &RgdTable, gate: &BTreeSet<String>, out: &mut Vec<Modifier>) {
    let mut gate = gate.clone();
    if let Some(r) = t.get("requirement_table").and_then(RgdValue::as_table) {
        words(r, &mut gate);
    }
    if t.get("usage_type").is_some() && t.get("value").is_some() {
        let name = t.get("$REF").and_then(RgdValue::as_str).unwrap_or("");
        out.push(Modifier {
            name: word(name).to_string(),
            value: num(t, &["value"]),
            gate,
        });
        return;
    }
    let asked = poz2_rgd::rgd_key_hash("requirement_table");
    for e in t.entries.iter().filter(|e| e.key_hash != asked) {
        if let RgdValue::Table(c) | RgdValue::List(c) = &e.value {
            modifiers(c, &gate, out);
        }
    }
}

fn modifiers_at(t: &RgdTable, path: &[&str]) -> Vec<Modifier> {
    let mut out = Vec::new();
    if let Some(t) = t.get_path(path).and_then(RgdValue::as_table) {
        modifiers(t, &BTreeSet::new(), &mut out);
    }
    out
}

fn product(mods: &[Modifier], name: &str) -> f32 {
    mods.iter()
        .filter(|m| m.name == name)
        .map(|m| m.value)
        .product()
}

/// Every multiplayer squad of the five armies: stem to file.
fn squads(l: &Live) -> BTreeMap<String, poz2_rgd::RgdFile> {
    l.sbps
        .iter()
        .filter(|(s, p)| {
            // The `proxy_` squads are the campaign map's placeholders.
            s.ends_with("_mp")
                && !s.starts_with("proxy_")
                && p.starts_with("attrib/sbps/races")
                && !p.contains("campaign")
        })
        .map(|(s, p)| (s.clone(), l.rgd(p)))
        .collect()
}

/// The entities a squad is made of.
fn entities(l: &Live, squad: &RgdTable) -> BTreeSet<String> {
    let mut all = BTreeSet::new();
    if let Some(t) = squad.get("squad_loadout_ext").and_then(RgdValue::as_table) {
        words(t, &mut all);
    }
    all.retain(|s| l.ebps.get(s).is_some_and(|p| p.contains("/races/")));
    all
}

/// Everything a squad applies to itself for as long as it lives, and the same of each kind of
/// entity in it.
fn passives(l: &Live, squad: &RgdTable) -> Vec<Vec<Modifier>> {
    let mut out = vec![modifiers_at(squad, &["squad_action_apply_ext"])];
    for e in entities(l, squad) {
        let e = l.rgd(&l.ebps[&e]);
        let mut all = modifiers_at(&e.root, &["action_apply_ext"]);
        all.extend(modifiers_at(&e.root, &["modifier_apply_ext"]));
        out.push(all);
    }
    out
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

/// The audit JD asked for: what every infantry, engineer, team-weapon and vehicle squad of the
/// installed game takes while it builds, repairs, salvages, plants a trap or runs.
#[test]
fn live_the_archive_says_what_m86_says_of_men_at_work() {
    let Some(l) = live() else {
        return;
    };
    let squads = squads(&l);
    assert!(squads.len() > 250, "{} squads", squads.len());
    let mut bad = Vec::new();
    let (mut builders, mut menders, mut runners) = (0, BTreeSet::new(), 0);
    let abilities: BTreeMap<String, String> = l
        .vfs
        .iter()
        .filter(|e| e.vfs_path.starts_with("attrib/abilities/") && !e.vfs_path.contains("campaign"))
        .filter_map(|e| {
            let stem = e.vfs_path.rsplit('/').next()?.strip_suffix(".rgd")?;
            Some((stem.to_string(), e.vfs_path.clone()))
        })
        .collect();
    // An ability's start_self_actions: (received accuracy, received damage, the veterancy that
    // ends them).
    let exposed = |stem: &str| -> Option<(f32, f32, Option<u8>)> {
        let a = l.rgd(abilities.get(stem)?);
        let mods = modifiers_at(
            &a.root,
            &["ability_bag", "action_list", "start_self_actions"],
        );
        let acc = product(&mods, "received_accuracy_modifier");
        let dmg = product(&mods, "received_damage_modifier");
        let vet = mods.iter().flat_map(|m| &m.gate).find_map(|g| {
            let v = g.strip_prefix("vet")?;
            v.parse::<u8>().ok()
        });
        Some((acc, dmg, vet))
    };
    for (stem, f) in &squads {
        let build = modifiers_at(&f.root, &["squad_engineer_ext", "in_construction_actions"]);
        let want = (
            product(&build, "received_accuracy_modifier"),
            product(&build, "received_damage_modifier"),
        );
        let got = crate::combat::situational_modifiers::build_received(stem);
        builders += u32::from(want != (1.0, 1.0));
        if !close(got.0, want.0) || !close(got.1, want.1) {
            bad.push(format!("{stem} builds at {got:?}, retail {want:?}"));
        }

        let run = modifiers_at(&f.root, &["squad_retreat_ext"]);
        let (veteran, run): (Vec<_>, Vec<_>) = run
            .into_iter()
            .partition(|m| m.gate.iter().any(|g| g.starts_with("vet")));
        let quarter = product(&veteran, "received_accuracy_modifier");
        let known = stem == crate::combat::situational_modifiers::RETREAT_VETERANS.0;
        if !close(quarter, if known { crate::combat::situational_modifiers::RETREAT_VETERANS.2 } else { 1.0 }) {
            bad.push(format!("{stem} retreats as a veteran at {quarter}"));
        }
        let want = product(&run, "received_accuracy_modifier");
        let half = crate::combat::situational_modifiers::RETREAT_HALF.contains(&stem.as_str());
        let got = if half {
            crate::combat::situational_modifiers::RETREAT_HALF_MULT
        } else {
            RETREAT_RECEIVED_ACCURACY_MULT
        };
        if run.iter().any(|m| m.name == "received_accuracy_modifier") {
            runners += 1;
            if !close(got, want) {
                bad.push(format!("{stem} retreats at {got}, retail {want}"));
            }
        } else if half {
            bad.push(format!("{stem} never retreats in retail"));
        }

        let mut names = BTreeSet::new();
        if let Some(t) = f.root.get("squad_ability_ext").and_then(RgdValue::as_table) {
            words(t, &mut names);
        }
        for a in names {
            let Some(want) = exposed(&a).filter(|w| (w.0, w.1) != (1.0, 1.0)) else {
                continue;
            };
            let got = if a.contains("repair") {
                menders.insert(stem.clone());
                let vet = want.2;
                let safe = crate::combat::situational_modifiers::REPAIR_SAFE_VET.iter().find(|(s, _)| s == stem);
                // `hack_invisi_pioneer_squad_mp` is no unit anybody fields.
                if a.starts_with("soviet_repair") || a.starts_with("west_german_repair") {
                    if safe.map(|s| s.1) != vet && !stem.starts_with("hack_") {
                        bad.push(format!(
                            "{stem} mends in safety at {safe:?}, retail {vet:?}"
                        ));
                    }
                } else if vet.is_some() {
                    bad.push(format!("{a} asks for veterancy {vet:?}"));
                }
                crate::combat::situational_modifiers::REPAIR_RECEIVED
            } else if a.contains("trap") || a.contains("volks") {
                crate::combat::situational_modifiers::TRAP_RECEIVED
            } else {
                continue;
            };
            if !close(got.0, want.0) || !close(got.1, want.1) {
                bad.push(format!("{stem} {a}: {got:?}, retail {want:?}"));
            }
        }
    }
    for a in ["engineer_salvage_wreck", "sapper_salvage_wreck"] {
        let want = exposed(a).unwrap_or_else(|| panic!("{a}: no such ability"));
        if !close(want.0, crate::combat::situational_modifiers::REPAIR_RECEIVED.0) || !close(want.1, crate::combat::situational_modifiers::REPAIR_RECEIVED.1) {
            bad.push(format!("{a}: retail {want:?}"));
        }
    }
    assert!(builders >= 40, "{builders} squads that build");
    assert!(menders.len() >= 12, "{menders:?}");
    assert!(runners >= 80, "{runners} squads that retreat");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The names of every passive modifier the installed game hangs on a multiplayer squad, and
/// where the sim has it. A name that is not here is a rule nobody has looked at.
const PASSIVES: &[(&str, &str)] = &[
    ("received_accuracy_modifier", "m86, m72 upgrades"),
    ("received_damage_modifier", "m86, m72 hull down"),
    ("received_suppression_squad_modifier", "m79"),
    ("accuracy_weapon_modifier", "m86, m72"),
    ("cooldown_weapon_modifier", "m86, stats"),
    ("reload_weapon_modifier", "m86, stats"),
    ("weapon_scatter", "m86"),
    ("weapon_suppression_modifier", "m86"),
    ("squad_weapon_accuracy_vs_retreating", "m86"),
    ("health_regeneration_modifier", "m86"),
    ("posture_speed_modifier", "m86, m64"),
    ("speed_maximum_modifier", "m86, m72"),
    ("sight_radius_modifier", "m86, m79 optics"),
    ("capture_enable_squad_modifier", "m86, okw_vehicles"),
    (
        "capture_rate_squad_modifier",
        "garrisoned guns do not capture",
    ),
    ("capture_revert_rate_squad_modifier", "upgrades"),
    ("range_weapon_modifier", "m72 hull down"),
    ("armor_modifier", "commander perks"),
    ("camouflage_enable", "m50"),
    ("enable_weapon_modifier", "m58 fire rules"),
    ("move_enable_modifier", "emplacements, hull down"),
    ("facing_only_enable", "17-pounder"),
    ("horizontal_speed_weapon_modifier", "251/17 travel lock"),
    ("hold_disable", "who may garrison"),
    ("ignore_snow_effects_modifier", "winter"),
    ("squad_chill_per_tick_modifier", "winter"),
    ("reinforce_radius_modifier", "reinforcement"),
    ("target_priority_squad_modifier", "targeting"),
    ("squad_slotitem_capacity", "slots"),
    ("entity_veterency_experience_modifier", "experience"),
    ("received_experience_squad_modifier", "experience"),
    ("squad_cost_manpower_modifier", "prices"),
    ("ability_cost_munition_multiplier", "prices"),
    ("ability_recharge_time_modifier", "forward HQ"),
    ("ability_max_range_modifier", "abilities"),
    ("damage_weapon_modifier", "x1.0 on three light tanks"),
    ("enable_visible_in_fow", "aircraft"),
    ("extended_sight_enable", "forward HQ"),
];

#[test]
fn live_the_archive_says_what_m86_says() {
    let Some(l) = live() else {
        return;
    };
    let mut bad = Vec::new();
    let mut check = |stem: &str, what: &str, got: f32, want: f32| {
        if !close(got, want) {
            bad.push(format!("{stem} {what}: {got}, retail {want}"));
        }
    };
    let mut new = BTreeSet::new();
    for (stem, f) in &squads(&l) {
        let s = stem.as_str();
        let parts = passives(&l, &f.root);
        let all = parts.concat();
        for m in &all {
            if !PASSIVES.iter().any(|(n, _)| *n == m.name) {
                new.insert(m.name.clone());
            }
        }
        // What holds without any condition: the squad's own, and that of the entity it does
        // most to (the 17-pounder and its pit say the same thing each for itself).
        let of = |part: &[Modifier], name: &str| -> f32 {
            part.iter()
                .filter(|m| m.name == name && m.gate.is_empty())
                .map(|m| m.value)
                .product()
        };
        let always = |name: &str| -> f32 {
            let entity = parts[1..].iter().map(|p| of(p, name));
            let most = entity.max_by(|a, b| (a - 1.0).abs().total_cmp(&(b - 1.0).abs()));
            of(&parts[0], name) * most.unwrap_or(1.0)
        };
        let table = |t: &[(&str, f32)]| t.iter().find(|r| r.0 == s).map_or(1.0, |r| r.1);
        let one_of = |t: &[&str], v: f32| if t.contains(&s) { v } else { 1.0 };
        let theater_of_war = s.starts_with("tow_");

        check(
            s,
            "received accuracy",
            one_of(crate::combat::situational_modifiers::EXPOSED_GUN_CREWS, crate::combat::situational_modifiers::EXPOSED_GUN_CREW_MULT),
            always("received_accuracy_modifier"),
        );
        // The emplacements are field defenses here.
        let emplacement = [
            "brit_17_pounder",
            "brit_3_inch_mortar",
            "brit_bofors",
            "forward_hq",
        ]
        .iter()
        .any(|e| s.starts_with(e));
        let tough = if emplacement {
            crate::combat::situational_modifiers::EMPLACEMENT_RECEIVED_DAMAGE
        } else {
            table(crate::combat::situational_modifiers::TOUGH)
        };
        let hit = always("received_damage_modifier");
        if !(emplacement && close(hit, 1.0)) {
            check(s, "received damage", tough, hit);
        }
        let at_home: f32 = all
            .iter()
            .filter(|m| {
                m.name == "received_damage_modifier" && m.gate.contains("required_sector_type")
            })
            .map(|m| m.value)
            .product();
        check(
            s,
            "received damage in a base sector",
            table(&[crate::combat::situational_modifiers::FORTIFIED_AT_HOME]),
            at_home,
        );
        if !theater_of_war {
            check(
                s,
                "accuracy",
                one_of(crate::combat::situational_modifiers::OSTRUPPEN, crate::combat::situational_modifiers::OSTRUPPEN_ACCURACY),
                always("accuracy_weapon_modifier"),
            );
        }
        check(
            s,
            "accuracy against men who run",
            one_of(crate::combat::situational_modifiers::SNIPERS_VS_RETREAT, crate::combat::situational_modifiers::SNIPER_VS_RETREAT_MULT),
            always("squad_weapon_accuracy_vs_retreating"),
        );
        let moving: f32 = all
            .iter()
            .filter(|m| m.name == "weapon_scatter" && m.gate.contains("not_moving"))
            .map(|m| m.value)
            .product();
        check(s, "scatter on the move", table(crate::combat::situational_modifiers::MOVING_SCATTER), moving);
        let steady = all
            .iter()
            .any(|m| m.name == "weapon_scatter" && m.gate.contains("vet2"));
        if steady != crate::combat::situational_modifiers::STEADY_FROM_VET.iter().any(|r| r.0 == s) {
            check(s, "steady at veterancy 2", 0.0, 1.0);
        }

        // Mending out of combat, by the veterancy it starts at; the Rangers' company perk
        // (`pm_rangers_vet_heal_perk`) is not one everybody has.
        let mend = all.iter().find(|m| {
            m.name == "health_regeneration_modifier" && !m.gate.iter().any(|g| g.starts_with("pm_"))
        });
        let vet = mend.map_or(0.0, |m| {
            let vet = m
                .gate
                .iter()
                .find_map(|g| g.strip_prefix("vet")?.parse().ok());
            vet.unwrap_or(0.0)
        });
        let ours = crate::combat::situational_modifiers::REGEN
            .iter()
            .map(|r| (r.0, r.1, crate::combat::situational_modifiers::REGEN_OUT_OF_COMBAT))
            .chain([crate::combat::situational_modifiers::KUBELWAGEN_REGEN])
            .find(|r| r.0 == s);
        check(
            s,
            "mends from veterancy",
            ours.map_or(0.0, |r| f32::from(r.1)),
            vet,
        );
        check(
            s,
            "mends",
            ours.map_or(0.0, |r| r.2),
            mend.map_or(0.0, |m| m.value),
        );

        let haste = all.iter().any(|m| {
            m.name == "posture_speed_modifier" && m.gate.contains("required_in_territory")
        });
        check(
            s,
            "faster in supply",
            f32::from(u8::from(crate::combat::situational_modifiers::HMG_HASTE.contains(&s))),
            f32::from(u8::from(haste)),
        );

        // Eyes.
        let sight = all.iter().find(|m| {
            m.name == "sight_radius_modifier"
                && m.value >= 5.0
                && !m.gate.contains("required_terrain_material")
        });
        let ours = crate::combat::situational_modifiers::SIGHT.iter().find(|r| r.0 == s);
        check(
            s,
            "sight",
            ours.map_or(0.0, |r| r.1),
            sight.map_or(0.0, |m| m.value),
        );
        if let (Some(m), Some(r)) = (sight, ours) {
            let when = if m.gate.contains("required_in_cover") {
                SightWhen::InCover
            } else if m.gate.contains("not_moving") {
                SightWhen::Halted
            } else {
                SightWhen::Always
            };
            assert_eq!(r.3, when, "{s}");
            assert!(r.2 == 0 || m.gate.contains(&format!("vet{}", r.2)), "{s}");
        }

        // Vehicles that take ground.
        let rate = num(
            &f.root,
            &[
                "squad_capture_strategic_point_ext",
                "capture_rate_multiplier",
            ],
        );
        let vehicle = l.sbps[s].contains("/vehicles/")
            && !s.contains("crew")
            && !s.contains("engy")
            && !s.contains("at_gun");
        if vehicle {
            let off = all
                .iter()
                .find(|m| m.name == "capture_enable_squad_modifier");
            let vet = match off {
                None => Some(0),
                Some(m) if m.gate.contains("vet2") => Some(2),
                Some(_) => None,
            };
            let want = vet.filter(|_| rate > 0.0 && s != "kubelwagen_squad_mp");
            let got = crate::combat::situational_modifiers::CAPTURES_ALONE.iter().find(|r| r.0 == s).map(|r| r.1);
            let n = |v: Option<u8>| v.map_or(-1.0, f32::from);
            check(s, "captures alone from veterancy", n(got), n(want));
        }
    }
    assert!(new.is_empty(), "modifiers nobody has looked at: {new:?}");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The houses of the installed game let a man out every [`crate::garrison::house_doors::DOOR_UNLOAD_SECS`], and a
/// hedgerow stops a shell and falls to three of an anti-tank gun.
#[test]
fn live_doors_and_hedgerows_of_the_archive() {
    let Some(l) = live() else {
        return;
    };
    let (mut houses, mut same) = (0, 0);
    let mut hedges = 0;
    for (stem, path) in l.ebps.iter().filter(|(_, p)| p.contains("/environment/")) {
        let f = l.rgd(path);
        let secs = num(&f.root, &["hold_ext", "unload_seconds"]);
        if secs > 0.0 {
            houses += 1;
            same += u32::from(close(secs, crate::garrison::house_doors::DOOR_UNLOAD_SECS));
        }
        if stem.starts_with("wild_hedge_") {
            hedges += 1;
            let hp = num(&f.root, &["health_ext", "hitpoints"]);
            assert!(close(hp, poz2_map::HEDGEROW_HP), "{stem}: {hp} HP");
            let stops = f
                .root
                .get_path(&["line_of_sight_ext", "is_shot_blocking"])
                .and_then(RgdValue::as_bool);
            // `wild_hedge_04_m11` belongs to a mission.
            assert_eq!(stops, Some(!stem.ends_with("_m11")), "{stem}");
        }
    }
    assert!(hedges > 0);
    assert!(houses > 100 && same * 10 > houses * 8, "{same} of {houses}");
}

/// Squads whose gun only fires when told to, or that have none: without the installed game their
/// stand-in keeps the reach of the barrage it fires.
const NO_GUN_OF_ITS_OWN: &[&str] = &[
    "brit_land_mattress_launcher_squad_mp",
    "churchill_avre_squad_mp",
    "dodge_wc51_50cal_squad_mp",
    "glider_commandos_only_mp",
    "goliath_mp",
    "howitzer_105mm_le_fh18_artillery_mp",
    "katyusha_bm-13n_squad_mp",
    "m1931_203mm_b-4_howitzer_artillery_commander_mp",
    "m1937_152mm_ml_20_artillery_mp",
    "m7b1_priest_squad_mp",
    "okw_howitzer_105mm_le_fh18_artillery_mp",
    "opel_blitz_squad_mp",
    "panzerwerfer_squad_mp",
    "sdkfz_251_wurfrahmen_40_halftrack_squad_mp",
    "sexton_spg_squad_mp",
    "sturmtiger_squad_mp",
    "t34_calliope_squad_mp",
    "zis_6_supply_truck_mp",
];

/// Every squad the sim fields shoots as far as its gun does in the installed game, with the
/// game's own files and with the tables that ship.
#[test]
fn live_bug637_every_gun_reaches_as_far_as_in_retail() {
    let Some(l) = live() else {
        return;
    };
    let shipped = ArmyStatsDb::defaults();
    let mut bad = Vec::new();
    let mut seen = 0;
    for stem in squads(&l).keys() {
        let Some(bp) = l.db.retail_unit_blueprint(stem) else {
            continue;
        };
        let w = &bp.weapon;
        match weapon_range(&l, &w.weapon_stem) {
            Some((_, max)) => {
                seen += 1;
                if !close(w.range_far, max) {
                    bad.push(format!(
                        "live {stem}: {} reaches {}, retail {max}",
                        w.weapon_stem, w.range_far
                    ));
                }
            }
            None => println!("{stem}: no weapon file ({:?})", w.weapon_stem),
        }
        if let Some(own) = shipped.retail_unit_blueprint(stem)
            && !NO_GUN_OF_ITS_OWN.contains(&stem.as_str())
            && !close(own.weapon.range_far, w.range_far)
        {
            bad.push(format!(
                "shipped {stem}: {} reaches {}, retail {} {}",
                own.weapon.weapon_stem, own.weapon.range_far, w.weapon_stem, w.range_far
            ));
        }
    }
    assert!(seen > 80, "{seen} guns");
    assert!(bad.is_empty(), "{seen} guns:\n{}", bad.join("\n"));
}

/// The anti-tank guns by name (m).
#[test]
fn bug637_anti_tank_guns_reach_sixty_metres() {
    let db = ArmyStatsDb::defaults();
    for (stem, want) in [
        ("m1937_53-k_45mm_at_gun_squad_mp", 60.0),
        ("m1942_zis-3_76mm_at_gun_squad_mp", 60.0),
        ("pak40_75mm_at_gun_squad_mp", 60.0),
        ("m1_57mm_at_gun_squad_mp", 60.0),
        ("brit_6_pounder_at_gun_squad_mp", 60.0),
        ("raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp", 55.0),
    ] {
        let bp = db.retail_unit_blueprint(stem).unwrap();
        assert_eq!(bp.weapon.range_far, want, "{stem}");
    }
}
