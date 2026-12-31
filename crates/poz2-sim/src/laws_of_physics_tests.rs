//! The seven rules every fight in a match stands on, each run in a live [`SimWorld`] with the
//! built-in stats, so the whole suite runs without the game installed:
//!
//! 1. cover shelters from its own side, and not at point-blank range;
//! 2. a retreat makes a squad faster, harder to hit and gets it off the ground;
//! 3. a pinned squad stays where it lies;
//! 4. indirect fire takes its time, scatters, and gives the gun away only when it hurts someone;
//! 5. guns meet the armor on the side they hit, turrets lead, houses stop shells, towed guns
//!    back up behind their shield;
//! 6. a blast fades with distance, for a lone sniper too;
//! 7. Command Points come from time, kills, losses and base buildings.
//!
//! What a single army's units do is in `faction_behavioral_parity_tests`.
use crate::combat::at_guns_and_beacons_tests::finished_defense;
use crate::*;
use poz2_map::portable_math::PortableMath;
use std::f32::consts::PI;

// ---- the field ------------------------------------------------------------------------------

/// Flat open ground 256 m square, two rich players, no squads and no base guns.
fn field(armies: [Faction; 2], seed: u64) -> SimWorld {
    let mut map = gameplay_tests::test_map(false);
    (map.cover.width, map.cover.height) = (128, 128);
    map.cover.cells = vec![0; 128 * 128];
    let mut w = SimWorld::from_map_with_setup(
        map,
        ArmyStatsDb::defaults(),
        &MatchSetup { seed, players: vec![(0, armies[0]), (1, armies[1])] },
    );
    w.squads.clear();
    w.buildings.retain(|b| b.kind != BuildingKind::BaseBunker);
    w.continue_after_victory = true;
    for p in &mut w.players {
        (p.resources.manpower, p.resources.munitions, p.resources.fuel) = (5000.0, 5000.0, 5000.0);
        p.popcap_max = 500;
    }
    w
}

const EAST: [Faction; 2] = [Faction::Soviet, Faction::Wehrmacht];

fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32, yaw: f32) {
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.cur_speed = 0.0;
    (sq.facing_yaw, sq.turret_yaw, sq.desired_facing) = (yaw, yaw, None);
}

fn squad(w: &mut SimWorld, player: PlayerId, role: SquadRole, x: f32, z: f32, yaw: f32) -> SquadId {
    let id = w.spawn_squad(player, role).unwrap();
    put(w, id, x, z, yaw);
    id
}

/// A squad that stands there and is shot at.
fn target(w: &mut SimWorld, player: PlayerId, role: SquadRole, x: f32, z: f32, yaw: f32) -> SquadId {
    let id = squad(w, player, role, x, z, yaw);
    w.squads.get_mut(&id).unwrap().hold_fire = true;
    id
}

fn secs(w: &mut SimWorld, s: f32) {
    for _ in 0..(s * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
    }
}

fn mend(w: &mut SimWorld, id: SquadId) {
    let sq = w.squads.get_mut(&id).unwrap();
    let full = sq.hp_per_model;
    sq.model_hps.fill(full);
    sq.current_model_hp = full;
    sq.suppression = 0.0;
}

fn go(squad_id: SquadId, x: f32, z: f32) -> SimCommand {
    SimCommand::Move { squad_id, x, z, facing: None }
}

fn at(w: &SimWorld, id: SquadId) -> (f32, f32) {
    (w.squads[&id].x, w.squads[&id].z)
}

fn apart(a: (f32, f32), b: (f32, f32)) -> f32 {
    dist_sq(a.0, a.1, b.0, b.1).sqrt()
}

/// Whether `team` fired a shell this tick.
fn shelled(w: &SimWorld, team: TeamId) -> bool {
    w.last_shots.iter().any(|s| s.team == team && s.is_cannon)
}

// ---- 1. cover -------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
enum Shelter {
    None,
    /// Sandbags 1.2 m north of the squad.
    Wall,
    House,
    Trench,
    /// A dug US fighting position.
    FightingPosition,
}

const HOUSE: u32 = 9001;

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
        half_w: 4.0,
        half_d: 4.0,
        ..Default::default()
    }
}

/// What makes a bunker the US army's own: it takes a squad.
fn dug_fighting_position() -> PlacedRetailConstruction {
    PlacedRetailConstruction {
        ebp: "fighting_position_mp".into(),
        category: ConstructionCategory::Bunker,
        runtime: ConstructionRuntime::Bunker { mg: false, reinforce_m: 0.0 },
        armed_at: None,
        fire_cd: 0.0,
        paid: (0.0, 0.0, 0.0),
    }
}

/// Health eight fights of 10 s take off a squad in `shelter` at the origin, shot at by
/// Grenadiers standing at `from`. Every man is mended and put back each tick, so only the
/// chance to hit and the damage of a hit count.
fn hurt(shelter: Shelter, from: (f32, f32)) -> f32 {
    let mut lost = 0.0;
    for seed in 0..8 {
        let mut w = field([Faction::UsForces, Faction::Wehrmacht], seed);
        match shelter {
            Shelter::None => {}
            Shelter::Wall => {
                finished_defense(&mut w, 0, FieldDefenseKind::Sandbags, 0.0, 1.2, 0.0);
            }
            Shelter::House => w.world_buildings.push(house(0.0, 0.0)),
            Shelter::Trench => {
                finished_defense(&mut w, 0, FieldDefenseKind::SlitTrench, 0.0, 0.0, 0.0);
            }
            Shelter::FightingPosition => {
                finished_defense(&mut w, 0, FieldDefenseKind::Bunker, 0.0, 0.0, 0.0);
            }
        }
        let men = target(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0, 0.0);
        let row: Vec<(f32, f32)> = (0..5).map(|i| ((i as f32 - 2.0) * 0.7, 0.0)).collect();
        match shelter {
            Shelter::House => assert!(w.enter_garrison(men, HOUSE)),
            Shelter::FightingPosition => {
                let id = w.field_defenses[0].id;
                w.retail_placed.insert(id, dug_fighting_position());
                put(&mut w, men, 0.0, -5.0, 0.0);
                w.apply_commands(0, &[SimCommand::GarrisonFightingPosition { squad_id: men, defense_id: id }]);
                secs(&mut w, 6.0);
                assert!(w.in_fighting_position(men), "seated");
            }
            _ => {}
        }
        let yaw = (-from.0).patan2(-from.1);
        let foe = squad(&mut w, 1, SquadRole::LineInfantry, from.0, from.1, yaw);
        w.squads.get_mut(&foe).unwrap().vision_radius = 60.0;
        for _ in 0..10 * SIM_TICK_HZ {
            let sq = w.squads.get_mut(&men).unwrap();
            if matches!(shelter, Shelter::None | Shelter::Wall | Shelter::Trench) {
                (sq.x, sq.z) = (0.0, 0.0);
                sq.slot_offsets.clone_from(&row);
            }
            let full = sq.total_hp();
            put(&mut w, foe, from.0, from.1, yaw);
            w.step();
            lost += full - w.squads[&men].total_hp();
            mend(&mut w, men);
        }
    }
    lost
}

/// Sandbags stop most of what comes from the far side of them, and nothing from their flank
/// or from behind.
#[test]
fn a_wall_shelters_from_its_front_only() {
    let open = hurt(Shelter::None, (0.0, 24.0));
    let front = hurt(Shelter::Wall, (0.0, 24.0));
    let rear = hurt(Shelter::Wall, (0.0, -24.0));
    let flank = hurt(Shelter::Wall, (24.0, 0.0));
    println!("open {open:.0}, wall in front {front:.0}, behind {rear:.0}, on the flank {flank:.0}");
    assert!(open > 400.0, "the Grenadiers shoot");
    assert!(front < open * 0.45, "green cover: {front} against {open}");
    assert!((rear / open - 1.0).abs() < 0.2, "from behind: {rear} against {open}");
    assert!((flank / open - 1.0).abs() < 0.2, "from the flank: {flank} against {open}");
}

/// Within 10 m the wall is worth nothing; a house, a trench and a fighting position still are.
#[test]
fn point_blank_fire_ignores_a_wall_but_not_a_garrison_or_a_trench() {
    let open = hurt(Shelter::None, (0.0, 8.0));
    let wall = hurt(Shelter::Wall, (0.0, 8.0));
    println!("open {open:.0}, wall {wall:.0} at 8 m");
    assert!((wall / open - 1.0).abs() < 0.2, "{wall} against {open} in the open");
    for shelter in [Shelter::House, Shelter::Trench, Shelter::FightingPosition] {
        let held = hurt(shelter, (0.0, 8.0));
        println!("{shelter:?} {held:.0}");
        assert!(held > 0.0 && held < open * 0.7, "{shelter:?}: {held} against {open} in the open");
    }
}

// ---- 2. retreat -----------------------------------------------------------------------------

/// Retail received accuracy 0.4 on the run: four hits in ten of those a standing squad takes.
#[test]
fn a_retreating_squad_is_hit_four_times_in_ten() {
    let hits = |retreating: bool| {
        let (mut shots, mut hits) = (0, 0);
        for seed in 0..48 {
            let mut w = field(EAST, seed);
            let men = target(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0, 0.0);
            squad(&mut w, 1, SquadRole::LineInfantry, 0.0, 20.0, PI);
            for _ in 0..12 * SIM_TICK_HZ {
                // Held on the spot, so that range and cover are the same for both.
                put(&mut w, men, 0.0, 0.0, 0.0);
                w.squads.get_mut(&men).unwrap().retreating = retreating;
                w.step();
                mend(&mut w, men);
                let volley = || w.last_shots.iter().filter(|s| s.team == 1);
                shots += volley().count();
                hits += volley().filter(|s| s.hit).count();
            }
        }
        assert!(shots > 500, "{shots} shots");
        hits as f32 / shots as f32
    };
    let (still, running) = (hits(false), hits(true));
    println!("{still:.3} of the shots hit a squad that stands, {running:.3} one that retreats");
    assert!((running / still - RETREAT_RECEIVED_ACCURACY_MULT).abs() < 0.08, "{running} of {still}");
}

/// A pinned squad gets up at the word, runs faster than it ever marches, and takes no cover.
#[test]
fn a_retreat_unpins_and_runs() {
    let mut w = field(EAST, 1);
    let men = target(&mut w, 0, SquadRole::LineInfantry, 40.0, 0.0, 0.0);
    w.apply_commands(0, &[go(men, 20.0, 0.0)]);
    secs(&mut w, 2.0);
    let march = w.squads[&men].cur_speed;
    pin(&mut w, men);
    secs(&mut w, 0.5);
    assert!(w.squads[&men].is_pinned() && w.squads[&men].cur_speed == 0.0);
    w.apply_commands(0, &[SimCommand::Retreat { squad_id: men }]);
    w.step();
    assert!(w.squads[&men].retreating && !w.squads[&men].is_pinned(), "up at once");
    let from = at(&w, men);
    secs(&mut w, 3.0);
    let run = w.squads[&men].cur_speed;
    println!("marches at {march:.2} m/s, runs at {run:.2} m/s");
    assert!(run > march * 1.3, "{run} m/s against {march}");
    assert!(apart(from, at(&w, men)) > march * 3.0);
    assert_eq!(w.effective_cover_against(&w.squads[&men], 60.0, 0.0).0, CoverLevel::Open);
}

// ---- 3. pinning -----------------------------------------------------------------------------

/// As if a machine gun had just hit it.
fn pin(w: &mut SimWorld, id: SquadId) {
    let tick = w.tick;
    let sq = w.squads.get_mut(&id).unwrap();
    sq.suppression = 1.0;
    sq.suppression_status = SuppressionStatus::Pinned;
    sq.last_suppression_hit_tick = Some(tick);
}

/// No order moves a pinned squad: neither the one it had nor a new one. It goes on with it
/// once it recovers.
#[test]
fn a_pinned_squad_lies_still_whatever_it_is_told() {
    for attack_move in [false, true] {
        for role in [SquadRole::LineInfantry, SquadRole::Pioneer, SquadRole::EliteInfantry] {
            let order = |id, z| {
                if attack_move {
                    SimCommand::AttackMove { squad_id: id, x: 0.0, z }
                } else {
                    go(id, 0.0, z)
                }
            };
            let mut w = field(EAST, 2);
            let men = squad(&mut w, 0, role, 0.0, 0.0, 0.0);
            w.apply_commands(0, &[order(men, 50.0)]);
            secs(&mut w, 1.5);
            assert!(at(&w, men).1 > 1.0, "under way");
            pin(&mut w, men);
            w.step();
            let lies = at(&w, men);
            for n in 0..5 * SIM_TICK_HZ {
                if n == 2 * SIM_TICK_HZ {
                    w.apply_commands(0, &[order(men, -50.0)]);
                }
                pin(&mut w, men);
                w.step();
                assert_eq!(w.squads[&men].cur_speed, 0.0, "{role:?}");
                assert_eq!(at(&w, men), lies, "{role:?} crept off");
            }
            w.squads.get_mut(&men).unwrap().suppression = 0.0;
            secs(&mut w, 3.0);
            assert!(at(&w, men).1 < lies.1 - 2.0, "{role:?} goes on");
        }
    }
}

// ---- 4. indirect fire -----------------------------------------------------------------------

/// Ticks until the shells of `id` are in the air.
fn first_shell(w: &mut SimWorld, id: SquadId, within_s: u32) -> Option<u32> {
    (1..=within_s * SIM_TICK_HZ).find(|_| {
        w.step();
        w.grenades.iter().any(|g| g.source_squad == Some(id))
    })
}

/// A mortar aims before its first shell, and first swings its tube if the target is behind it.
#[test]
fn a_mortar_lays_and_aims_before_its_first_shell() {
    let delay = |yaw: f32| {
        let mut w = field(EAST, 3);
        let tube = squad(&mut w, 0, SquadRole::Mortar, 0.0, 0.0, yaw);
        w.squads.get_mut(&tube).unwrap().setup_progress = 1.0;
        let eyes = target(&mut w, 0, SquadRole::LineInfantry, 14.0, 34.0, 0.0);
        target(&mut w, 1, SquadRole::LineInfantry, 0.0, 50.0, PI);
        w.squads.get_mut(&eyes).unwrap().vision_radius = 60.0;
        first_shell(&mut w, tube, 25).expect("it fires") as f32 * SIM_DT
    };
    let (ahead, behind) = (delay(0.0), delay(PI));
    println!("first shell after {ahead:.1} s to the front, {behind:.1} s to the rear");
    assert!(ahead >= 2.5, "aims, then winds up: after {ahead} s");
    assert!(behind >= ahead + 0.5, "{behind} s with the tube the wrong way round");
}

/// Shells fall round the mark, not on it, and never far from it: those of a barrage and those
/// of a mortar told to shoot at the ground.
#[test]
fn shells_scatter_round_the_point_they_are_meant_for() {
    let mark = (0.0, 55.0);
    for barrage in [true, false] {
        let mut falls: Vec<(f32, f32)> = Vec::new();
        for seed in 0..12 {
            let mut w = field(EAST, seed);
            let tube = squad(&mut w, 0, SquadRole::Mortar, 0.0, 0.0, 0.0);
            let order = if barrage {
                SimCommand::Barrage { squad_id: tube, x: mark.0, z: mark.1 }
            } else {
                SimCommand::AttackGround { squad_id: tube, x: mark.0, z: mark.1 }
            };
            w.apply_commands(0, &[order]);
            w.step();
            assert!(w.explosions.is_empty(), "nothing bursts as the order is given");
            let mut seen = std::collections::BTreeSet::new();
            for _ in 0..40 * SIM_TICK_HZ {
                w.step();
                for g in w.grenades.iter().filter(|g| g.source_squad == Some(tube)) {
                    if seen.insert(g.id) {
                        falls.push((g.target_x, g.target_z));
                    }
                }
            }
        }
        let off: Vec<f32> = falls.iter().map(|&f| apart(f, mark)).collect();
        let mean = off.iter().sum::<f32>() / off.len() as f32;
        let worst = off.iter().copied().fold(0.0, f32::max);
        println!("{} shells, {mean:.1} m off on average, {worst:.1} m at worst", off.len());
        assert!(off.len() >= 30, "{} shells", off.len());
        assert!(mean > 0.8, "no two shells take the same hole: {mean} m");
        assert!(worst < 20.0, "{worst} m");
        let spread = |f: fn(&(f32, f32)) -> f32| {
            let v: Vec<f32> = falls.iter().map(f).collect();
            v.iter().copied().fold(f32::MIN, f32::max) - v.iter().copied().fold(f32::MAX, f32::min)
        };
        assert!(spread(|f| f.0) > 1.0 && spread(|f| f.1) > 1.0, "both ways");
    }
}

/// A mortar in the fog stays there while its shells hit nothing, and shows once one hurts a man.
#[test]
fn a_mortar_is_given_away_by_the_harm_it_does() {
    for on_target in [false, true] {
        let mut w = field(EAST, 4);
        let tube = squad(&mut w, 0, SquadRole::Mortar, 0.0, 0.0, 0.0);
        let men = target(&mut w, 1, SquadRole::LineInfantry, 0.0, 60.0, PI);
        w.squads.get_mut(&men).unwrap().vision_radius = 20.0;
        let mark = if on_target { (0.0, 60.0) } else { (0.0, 25.0) };
        w.apply_commands(0, &[SimCommand::Barrage { squad_id: tube, x: mark.0, z: mark.1 }]);
        let (mut fell, mut harmed, mut seen) = (0, false, false);
        for _ in 0..40 * SIM_TICK_HZ {
            w.step();
            fell += w.explosions.len();
            harmed |= w.squads[&men].total_hp() < w.squads[&men].hp_per_model * w.squads[&men].models as f32;
            harmed |= w.squads[&men].models < w.squads[&men].max_models;
            let shows = w.is_squad_visible_to_team(tube, 1);
            assert!(!shows || harmed, "seen before a shell hurt anyone");
            seen |= shows;
            mend(&mut w, men);
        }
        assert!(fell > 0, "shells burst");
        assert_eq!((harmed, seen), (on_target, on_target));
    }
}

// ---- 5. tanks and towed guns ----------------------------------------------------------------

/// Share of the hits of `gun` on a tank at 30 m that go through, and the damage of each.
fn through_armor(gun: SquadRole, armies: [Faction; 2], show_rear: bool) -> (f32, Vec<f32>, f32) {
    let (mut hits, mut pens, mut dealt) = (0, 0, Vec::new());
    let mut ratio = 0.0;
    for seed in 0..20 {
        let mut w = field(armies, seed);
        let yaw = if show_rear { 0.0 } else { PI };
        let tank = target(&mut w, 1, SquadRole::LightTank, 0.0, 30.0, yaw);
        let pak = squad(&mut w, 0, gun, 0.0, 0.0, 0.0);
        w.squads.get_mut(&pak).unwrap().setup_progress = 1.0;
        {
            let (g, t) = (&w.squads[&pak], &w.squads[&tank]);
            let armor = if show_rear { t.armor_rear } else { t.armor_front };
            ratio = (g.weapon.interp_penetration(30.0) / armor).min(1.0);
        }
        for _ in 0..60 * SIM_TICK_HZ {
            put(&mut w, tank, 0.0, 30.0, yaw);
            mend(&mut w, tank);
            let full = w.squads[&tank].total_hp();
            w.step();
            for s in w.last_shots.iter().filter(|s| s.team == 0 && s.is_cannon && s.hit) {
                hits += 1;
                pens += u32::from(s.penetrated);
            }
            let lost = full - w.squads[&tank].total_hp();
            if lost > 1.0 {
                dealt.push(lost);
            }
        }
    }
    assert!(hits > 60, "{hits} hits");
    (pens as f32 / hits as f32, dealt, ratio)
}

/// Penetration over armor is the chance to go through. The rear armor is thinner, and that is
/// all a shot from behind has going for it: the damage is the same.
#[test]
fn a_shot_meets_the_armor_it_hits_and_the_rear_takes_no_extra_damage() {
    let armies = [Faction::Soviet, Faction::Wehrmacht];
    let (front, front_dmg, front_odds) = through_armor(SquadRole::LightTank, armies, false);
    let (rear, rear_dmg, rear_odds) = through_armor(SquadRole::LightTank, armies, true);
    println!("front {front:.2} of the hits (odds {front_odds:.2}), rear {rear:.2} (odds {rear_odds:.2})");
    assert!(front_odds < 0.8 && rear_odds >= 1.0, "a pairing the armor decides");
    assert!((front - front_odds).abs() < 0.12, "{front} against {front_odds}");
    assert!((rear - rear_odds).abs() < 0.02, "{rear} against {rear_odds}");
    let most = |v: &[f32]| v.iter().copied().fold(0.0, f32::max);
    assert!((most(&front_dmg) - most(&rear_dmg)).abs() < 1.0, "{} and {}", most(&front_dmg), most(&rear_dmg));
}

fn turret_off(w: &SimWorld, id: SquadId) -> f32 {
    wrap_angle(w.squads[&id].turret_yaw - w.squads[&id].facing_yaw)
}

/// The turret comes round while the gun loads, and swings back once there is nobody left.
#[test]
fn a_turret_leads_the_gun_and_returns_when_idle() {
    let mut w = field(EAST, 5);
    let tank = squad(&mut w, 0, SquadRole::LightTank, 0.0, 0.0, 0.0);
    let foe = target(&mut w, 1, SquadRole::LightTank, 25.0, 0.0, 0.0);
    w.squads.get_mut(&tank).unwrap().shot_cooldown = 6.0;
    let mut laid = None;
    for n in 0..5 * SIM_TICK_HZ {
        w.step();
        assert!(!shelled(&w, 0), "still loading");
        if (turret_off(&w, tank) - PI / 2.0).abs() < 0.06 {
            laid.get_or_insert(n);
        }
    }
    assert!(laid.is_some(), "on the enemy before the gun is loaded: {}", turret_off(&w, tank));
    assert!(w.squads[&tank].facing_yaw.abs() < 0.05, "the hull stays");
    w.squads.remove(&foe);
    secs(&mut w, 20.0);
    assert!(turret_off(&w, tank).abs() < 0.01, "back to the front");
}

/// Damage a gun does in 25 s to a tank with a house between them.
fn past_a_house(weapon_stem: Option<&str>, house_x: f32) -> f32 {
    let mut w = field(EAST, 6);
    w.world_buildings.push(house(house_x, 17.0));
    let gun = squad(&mut w, 0, SquadRole::AtGun, 0.0, 0.0, 0.0);
    if let Some(stem) = weapon_stem {
        let sq = w.squads.get_mut(&gun).unwrap();
        sq.weapon.weapon_stem = stem.into();
    }
    let tank = target(&mut w, 1, SquadRole::LightTank, 0.0, 34.0, PI);
    let eyes = target(&mut w, 0, SquadRole::LineInfantry, 25.0, 32.0, 0.0);
    w.squads.get_mut(&eyes).unwrap().vision_radius = 60.0;
    w.apply_commands(0, &[SimCommand::AttackSquad { squad_id: gun, target_id: tank }]);
    let full = w.squads[&tank].total_hp();
    for _ in 0..25 * SIM_TICK_HZ {
        let sq = w.squads.get_mut(&gun).unwrap();
        (sq.x, sq.z) = (0.0, 0.0);
        w.step();
        if !w.squads.contains_key(&tank) {
            return full;
        }
    }
    full - w.squads[&tank].total_hp()
}

/// A standing house takes the shell meant for the tank behind it; the PaK 43 shoots through.
#[test]
fn a_house_stops_a_shell_unless_a_pak_43_fires_it() {
    assert!(past_a_house(None, 60.0) > 0.0, "a clear shot");
    assert_eq!(past_a_house(None, 0.0), 0.0, "a house in the way");
    assert!(past_a_house(Some("pak43_88mm_mp"), 0.0) > 0.0, "retail `ignore_shot_blocking`");
}

/// An anti-tank gun told to back up keeps its shield to the enemy all the way.
#[test]
fn an_anti_tank_gun_reverses_behind_its_shield() {
    for army in Faction::all() {
        let foe = if matches!(army, Faction::Wehrmacht | Faction::Okw) { Faction::Soviet } else { Faction::Wehrmacht };
        let mut w = field([army, foe], 7);
        let gun = squad(&mut w, 0, SquadRole::AtGun, 0.0, 0.0, 0.0);
        secs(&mut w, 6.0);
        w.apply_commands(0, &[SimCommand::ReverseMove { squad_id: gun, x: 0.0, z: -12.0 }]);
        for _ in 0..14 * SIM_TICK_HZ {
            w.step();
            assert!(w.squads[&gun].facing_yaw.abs() < 0.1, "{army:?} turned its gun round");
        }
        assert!(at(&w, gun).1 < -11.0, "{army:?} got to {:?}", at(&w, gun));
        assert!(w.squads[&gun].is_deployed(), "{army:?}: down again");
    }
}

/// A tank told to attack a squad that then slips into the fog shoots back at the gun that is
/// hitting it, and stays on its order while it can see the squad.
#[test]
fn an_attack_order_on_a_lost_target_does_not_silence_the_gun() {
    for lost in [true, false] {
        let mut w = field([Faction::Okw, Faction::Soviet], 8);
        let tank = squad(&mut w, 0, SquadRole::LightTank, 0.0, 0.0, 0.0);
        let men = target(&mut w, 1, SquadRole::LineInfantry, 0.0, 30.0, PI);
        w.update_team_intel();
        w.apply_commands(0, &[SimCommand::AttackSquad { squad_id: tank, target_id: men }]);
        w.step();
        if lost {
            put(&mut w, men, 90.0, 90.0, 0.0);
            w.squads.get_mut(&men).unwrap().firing_reveal_ticks = 0;
            assert!(!w.is_squad_visible_to_team(men, 0));
        }
        let gun = target(&mut w, 1, SquadRole::LightTank, 8.0, 32.0, PI);
        let mut on_gun = false;
        for _ in 0..8 * SIM_TICK_HZ {
            mend(&mut w, men);
            w.step();
            on_gun |= w.squads[&gun].last_damaged_tick.is_some()
                || w.last_shots.iter().any(|s| s.team == 0 && s.is_cannon && apart(s.to, at(&w, gun)) < 4.0);
        }
        assert_eq!(on_gun, lost, "target lost: {lost}");
    }
}

// ---- 6. blasts ------------------------------------------------------------------------------

/// What a blast of 100 damage and 6 m does to `role` standing `d` metres from it.
fn splash(role: SquadRole, d: f32) -> f32 {
    let mut w = field(EAST, 9);
    let men = target(&mut w, 1, role, 0.0, 0.0, 0.0);
    let sq = w.squads.get_mut(&men).unwrap();
    sq.slot_offsets.fill((0.0, 0.0));
    sq.hp_per_model = 1.0e4;
    sq.model_hps.fill(1.0e4);
    let (full, n) = (sq.total_hp(), sq.models as f32);
    let steep = stats::AoeProfile {
        near_frac: 0.2,
        mid_frac: 0.4,
        far_frac: 0.8,
        mid_mult: 0.35,
        far_mult: 0.05,
        ..stats::AoeProfile::default()
    };
    w.apply_aoe_blast_hit(d, 0.0, 6.0, 100.0, 0.0, None, 0.0, steep, None);
    (full - w.squads[&men].total_hp()) / n
}

/// A sniper alone takes the same splash as each man of a squad: a twentieth at the edge of this
/// blast, not the 15 % that is the floor for hulls.
#[test]
fn a_blast_fades_the_same_for_a_sniper_as_for_a_squad() {
    for (d, want) in [(0.0, 100.0), (1.0, 100.0), (2.4, 35.0), (3.6, 20.0), (4.8, 5.0), (5.9, 5.0), (6.5, 0.0)] {
        let (alone, each) = (splash(SquadRole::Sniper, d), splash(SquadRole::LineInfantry, d));
        println!("{d} m: {alone:.1} to a sniper, {each:.1} to each rifleman");
        assert!((alone - want).abs() < 0.6, "{alone} at {d} m, not {want}");
        assert!((alone - each).abs() < 0.6, "{alone} and {each} at {d} m");
    }
}

/// A tank told to shoot at the ground splashes like any shell: a sniper 4 m from the burst
/// lives, one it lands on does not.
#[test]
fn a_shell_fired_at_the_ground_fades_with_distance_too() {
    let after = |d: f32| {
        let mut w = field(EAST, 9);
        let tank = squad(&mut w, 0, SquadRole::LightTank, 0.0, 0.0, 0.0);
        let sniper = target(&mut w, 1, SquadRole::Sniper, d, 25.0, PI);
        w.apply_commands(0, &[SimCommand::AttackGround { squad_id: tank, x: 0.0, z: 25.0 }]);
        for _ in 0..12 * SIM_TICK_HZ {
            // The gun alone counts: no machine gun, and a man who holds his spot.
            w.squads.get_mut(&tank).unwrap().secondary_weapons.clear();
            w.step();
            if w.last_explosions.iter().any(|e| apart((e.x, e.z), (0.0, 25.0)) < 1.0) {
                break;
            }
        }
        w.squads.get(&sniper).map_or(0.0, |s| s.total_hp() / s.hp_per_model)
    };
    let (hit, near) = (after(0.0), after(4.0));
    println!("a sniper keeps {hit:.2} of his health under the shell, {near:.2} at 4 m");
    assert!(hit < 0.1, "{hit}");
    assert!(near > 0.9, "{near}");
}

// ---- 7. Command Points ----------------------------------------------------------------------

/// Command experience `player` has gathered in the match, less what time alone brought.
fn earned(w: &SimWorld, player: usize) -> f32 {
    let p = &w.players[player];
    p.command_points as f32 * w.stats.tuning.command_point_cost(0) + p.command_xp - w.tick as f32 * CP_XP_PASSIVE_PER_TICK
}

/// Time pays every player alike; taking ground pays nobody.
#[test]
fn ground_earns_no_command_experience() {
    let mut w = field(EAST, 10);
    let start = earned(&w, 0);
    let (x, z) = (w.points[0].x, w.points[0].z);
    squad(&mut w, 0, SquadRole::LineInfantry, x, z, 0.0);
    let mut took = false;
    for _ in 0..90 * SIM_TICK_HZ {
        w.step();
        took |= w.points[0].owner_team == Some(0);
    }
    assert!(took, "the squad takes the point");
    for p in 0..2 {
        assert!((earned(&w, p) - start).abs() < 0.5, "player {p}: {}", earned(&w, p) - start);
    }
    // A point about every seven minutes on time alone.
    let minutes = w.stats.tuning.command_point_cost(0) / CP_XP_PASSIVE_PER_TICK / SIM_TICK_HZ as f32 / 60.0;
    assert!((6.0..8.0).contains(&minutes), "{minutes} min");
}

/// A man pays his price to the side that killed him and to the one that lost him.
#[test]
fn kills_and_losses_pay_the_price_of_the_fallen() {
    let mut w = field(EAST, 11);
    let men = target(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0, 0.0);
    squad(&mut w, 1, SquadRole::LineInfantry, 0.0, 14.0, PI);
    w.step();
    let price = w.squads[&men].cost_mp / w.squads[&men].max_models as f32;
    let start = [earned(&w, 0), earned(&w, 1)];
    let stood = w.squads[&men].models;
    for _ in 0..60 * SIM_TICK_HZ {
        w.step();
        if w.squads[&men].models <= stood - 2 {
            break;
        }
    }
    let fell = (stood - w.squads[&men].models) as f32;
    assert!(fell >= 2.0);
    for (p, from) in start.into_iter().enumerate() {
        let got = earned(&w, p) - from;
        assert!((got - fell * price).abs() < 1.0, "player {p}: {got} for {fell} men at {price}");
    }
}

/// A finished base building pays its builder what it cost: manpower once, fuel five times.
#[test]
fn a_base_building_pays_its_price() {
    let mut w = field(EAST, 12);
    let start = earned(&w, 0);
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    squad(&mut w, 0, SquadRole::Pioneer, hx, hz - 20.0, 0.0);
    let (x, z) = (w.players[0].hq_x + 4.0, w.players[0].hq_z - 28.0);
    w.apply_commands(0, &[SimCommand::BuildStructure { kind: BuildingKind::Barracks, x, z }]);
    for _ in 0..240 * SIM_TICK_HZ {
        w.step();
        if w.has_building(0, BuildingKind::Barracks) {
            break;
        }
    }
    assert!(w.has_building(0, BuildingKind::Barracks), "built");
    let price = building_construction_xp(&w.stats.tuning, Faction::Soviet, BuildingKind::Barracks) as f32;
    assert!(price > 50.0);
    assert!((earned(&w, 0) - start - price).abs() < 1.0, "{} for {price}", earned(&w, 0) - start);
}
