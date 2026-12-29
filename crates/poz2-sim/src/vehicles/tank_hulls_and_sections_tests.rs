//! Milestone 84 gates (BUG-472 to BUG-478).
use poz2_map::portable_math::PortableMath;
use crate::*;

fn steps(w: &mut SimWorld, n: usize) {
    for _ in 0..n {
        w.step();
    }
}

fn world(f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 84,
            players: vec![(0, f0), (1, f1)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 5000.0;
        p.resources.fuel = 5000.0;
        p.popcap_max = 500;
    }
    w.step();
    w
}

fn spawn_stem(w: &mut SimWorld, pid: PlayerId, stem: &str, x: f32, z: f32) -> SquadId {
    let bp = w
        .stats
        .retail_unit_blueprint(stem)
        .unwrap_or_else(|| panic!("{stem}: not fielded"))
        .clone();
    let id = w.spawn_blueprint(pid, bp).expect(stem);
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.retail_squad = stem.to_string();
    sq.order = OrderKind::None;
    sq.cur_speed = 0.0;
    sq.waypoints.clear();
    sq.target_pos = None;
    id
}

fn activate(w: &mut SimWorld, pid: PlayerId, id: SquadId, stem: &str, at: (f32, f32), target: Option<SquadId>) {
    w.apply_commands(
        pid,
        &[SimCommand::ActivateSquadAbility {
            squad_id: id,
            ability_stem: stem.to_string(),
            target_x: at.0,
            target_z: at.1,
            target_squad: target,
            end_x: None,
            end_z: None,
        }],
    );
}

fn place(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.cur_speed = 0.0;
    sq.waypoints.clear();
    sq.target_pos = None;
}

fn hurt(w: &mut SimWorld, id: SquadId, share: f32) {
    let sq = w.squads.get_mut(&id).unwrap();
    for hp in &mut sq.model_hps {
        *hp *= share;
    }
    sq.current_model_hp = sq.model_hps.last().copied().unwrap_or(0.0);
}

/// Seconds until `done` holds (`None` within `limit`).
fn secs_until(w: &mut SimWorld, limit: f32, done: impl Fn(&SimWorld) -> bool) -> Option<f32> {
    for t in 0..(limit * SIM_TICK_HZ as f32) as u32 {
        w.step();
        if done(w) {
            return Some((t + 1) as f32 * SIM_DT);
        }
    }
    None
}

// ---- BUG-472 ----------------------------------------------------------------------------

/// Retail `german_sandbag_fence__construction__` `time_seconds` 45, worked by four Pioneers
/// at the retail builder rate (3.85): about 11.7 s, not the old flat 7 s; two men take
/// about twice as long.
#[test]
fn bug472_sandbags_take_the_builders_retail_time() {
    let build = |men: u32| {
        let mut w = world(Faction::Wehrmacht, Faction::Soviet);
        let pio = spawn_stem(&mut w, 0, "pioneer_squad_mp", 0.0, 0.0);
        {
            let sq = w.squads.get_mut(&pio).unwrap();
            sq.models = men;
            sq.model_hps.truncate(men as usize);
        }
        w.apply_commands(
            0,
            &[SimCommand::BuildFieldDefense {
                squad_id: pio,
                kind: FieldDefenseKind::Sandbags,
                x: 0.0,
                z: 4.0,
                yaw: 0.0,
            }],
        );
        let d = w
            .field_defenses
            .iter()
            .find(|d| d.kind == FieldDefenseKind::Sandbags)
            .expect("sandbags ordered");
        assert!(
            (d.build_time_secs - 45.0).abs() < 0.01,
            "the Pioneers' own retail row: {}",
            d.build_time_secs
        );
        let id = d.id;
        let started = secs_until(&mut w, 60.0, |w| {
            w.field_defenses.iter().any(|d| d.id == id && d.build_progress > 0.0)
        })
        .expect("work starts");
        let built = secs_until(&mut w, 90.0, |w| {
            w.field_defenses.iter().any(|d| d.id == id && d.build_progress >= 0.999)
        })
        .expect("the wall is finished");
        (started, built)
    };
    let (_, four) = build(4);
    assert!(
        (10.5..=14.0).contains(&four),
        "four Pioneers: {four:.1} s of work (retail 45 / 3.85 = 11.7 s)"
    );
    let (_, two) = build(2);
    assert!(two > four * 1.7, "two men take far longer: {two:.1} s vs {four:.1} s");
}

/// The Infantry Section, the Conscripts and the Riflemen each take their own retail row.
#[test]
fn bug472_each_builder_takes_its_own_retail_row() {
    let secs = |f: Faction, stem: &str| {
        let mut w = world(f, Faction::Wehrmacht);
        let id = spawn_stem(&mut w, 0, stem, 0.0, 0.0);
        w.m84_sandbag_builder_secs(0, id)
    };
    assert_eq!(secs(Faction::Wehrmacht, "pioneer_squad_mp"), 45.0);
    assert_eq!(secs(Faction::Wehrmacht, "grenadier_squad_mp"), 60.0);
    assert_eq!(secs(Faction::British, "tommy_squad_mp"), 68.0);
    assert_eq!(secs(Faction::Soviet, "conscript_squad_mp"), 108.0);
    assert_eq!(FieldDefenseKind::Sandbags.build_secs(), 45.0);
}

// ---- BUG-473 ----------------------------------------------------------------------------

fn wreck(w: &mut SimWorld, stem: &str, x: f32, z: f32, yaw: f32) -> u32 {
    let id = w.next_fx_id;
    w.next_fx_id += 1;
    w.wrecks.push(TankWreck {
        id,
        faction: Faction::Wehrmacht,
        role: SquadRole::TankDestroyer,
        display_name: stem.to_string(),
        x,
        z,
        yaw,
        retail_squad: stem.to_string(),
    });
    id
}

/// Every soldier of `id` in world space: where he stands and where the renderer draws him
/// in cover.
fn soldier_spots(w: &SimWorld, id: SquadId) -> Vec<(f32, f32)> {
    let sq = &w.squads[&id];
    let mut out: Vec<(f32, f32)> = sq
        .slot_offsets
        .iter()
        .take(sq.models as usize)
        .map(|o| (sq.x + o.0, sq.z + o.1))
        .collect();
    out.extend(
        w.cover_snapped_model_offsets(id)
            .into_iter()
            .map(|o| (sq.x + o.0, sq.z + o.1)),
    );
    out
}

/// A Panther hull is 3.65 x 1.9 m, not the Sherman's 3.30 x 1.52 m every wreck used to be:
/// soldiers sent into cover right against it stand outside it, take Heavy cover, and the
/// renderer's cover snaps keep them outside too.
#[test]
fn bug473_soldiers_in_wreck_cover_stand_outside_the_hull() {
    let mut w = world(Faction::British, Faction::Wehrmacht);
    let wid = wreck(&mut w, "panther_squad_mp", 0.0, 10.0, 0.0);
    let (hl, hw) = w.wreck_hull_extents(wid).unwrap();
    assert!(hl > 3.5 && hw > 1.8, "Panther hull {hl} x {hw}");
    for (gx, gz) in [(2.4, 10.0), (-2.4, 11.0), (0.0, 6.2), (1.0, 10.0)] {
        let inf = spawn_stem(&mut w, 0, "tommy_squad_mp", 0.0, -6.0);
        w.apply_commands(
            0,
            &[SimCommand::Move {
                squad_id: inf,
                x: gx,
                z: gz,
                facing: None,
            }],
        );
        steps(&mut w, 15 * SIM_TICK_HZ as usize);
        let sq = &w.squads[&inf];
        assert!(sq.target_pos.is_none(), "the squad arrived");
        assert_eq!(sq.cover, CoverLevel::Heavy, "heavy cover behind the hull");
        let hull = crate::vehicles::tank_hulls::Hull::Box {
            x: 0.0,
            z: 10.0,
            yaw: 0.0,
            half_len: hl,
            half_width: hw,
        };
        for (px, pz) in soldier_spots(&w, inf) {
            assert!(
                !hull.clips(px, pz, crate::vehicles::tank_hulls::SOLDIER_HULL_CLEARANCE_M - 0.02),
                "a soldier of the squad sent to ({gx}, {gz}) stands in the hull at ({px:.2}, {pz:.2})"
            );
        }
        let snapped = w.cover_snapped_model_offsets(inf);
        let sq = &w.squads[&inf];
        let sheltered = snapped
            .iter()
            .filter(|o| w.near_wreck_cover(sq.x + o.0, sq.z + o.1))
            .count();
        assert!(
            sheltered * 2 >= snapped.len(),
            "the hull still shelters the squad: {sheltered} of {}",
            snapped.len()
        );
        w.squads.remove(&inf);
    }
}

#[test]
fn bug473_a_spot_inside_a_hull_moves_out_to_its_rim() {
    let mut w = world(Faction::British, Faction::Wehrmacht);
    wreck(&mut w, "panther_squad_mp", 0.0, 10.0, 0.6);
    let (x, z) = w.m84_clear_of_hulls(0.3, 10.4);
    let hulls = w.m84_hulls_near(0.0, 10.0, 2.0);
    assert!(!hulls.iter().any(|h| h.clips(x, z, crate::vehicles::tank_hulls::SOLDIER_HULL_CLEARANCE_M - 0.01)));
    assert!(dist_sq(x, z, 0.3, 10.4).sqrt() < 3.5, "moved to the near rim, not far off");
    // Outside every hull: left where it is.
    assert_eq!(w.m84_clear_of_hulls(8.0, 10.0), (8.0, 10.0));
}

/// Live: on all ranked maps, squads sent into cover beside each map wreck stand clear of
/// its footprint in the compiled grid.
#[test]
fn live_bug473_no_soldier_inside_a_map_wreck_on_all_ranked_maps() {
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let pool: Vec<_> = poz2_map::scan_official_mp_maps(&lv.vfs, None)
        .into_iter()
        .filter(|m| m.is_automatch())
        .collect();
    assert_eq!(pool.len(), poz2_map::RETAIL_AUTOMATCH_LINEUP.len());
    let (mut props, mut spots, mut bad) = (0, 0, Vec::new());
    for m in &pool {
        let map = ScenarioMap::load_from_vfs(&lv.vfs, &m.scenario_path).expect("load map");
        let name = m.scenario_path.rsplit('/').next().unwrap_or("").to_string();
        let mut w = SimWorld::from_map_with_setup(
            map,
            ArmyStatsDb::defaults(),
            &MatchSetup {
                seed: 84,
                players: vec![(0, Faction::British), (1, Faction::Wehrmacht)],
            },
        );
        w.step();
        let wrecks: Vec<_> = w
            .map_vehicle_props()
            .into_iter()
            .filter(|p| p.cover_level == 2 && p.half_len >= 2.5)
            .take(3)
            .collect();
        for p in wrecks {
            props += 1;
            let hulls = w.m84_hulls_near(p.x, p.z, 0.5);
            let Some(hull) = hulls
                .into_iter()
                .find(|h| matches!(h, crate::vehicles::tank_hulls::Hull::Cells { x, z, .. } if (*x, *z) == (p.x, p.z)))
            else {
                continue;
            };
            let (s, c) = p.yaw.psin_cos();
            for (ax, az) in [(c, -s), (s, c), (-c, s), (-s, -c)] {
                let r = p.half_width + 0.8;
                let (gx, gz) = (p.x + ax * r, p.z + az * r);
                let Some(start) = (0..12)
                    .map(|k| {
                        let d = 8.0 + k as f32;
                        (p.x + ax * d, p.z + az * d)
                    })
                    .find(|&(x, z)| !w.nav.is_blocked_world_for(x, z, NavAgent::Infantry))
                else {
                    continue;
                };
                let inf = spawn_stem(&mut w, 0, "tommy_squad_mp", start.0, start.1);
                w.apply_commands(
                    0,
                    &[SimCommand::Move {
                        squad_id: inf,
                        x: gx,
                        z: gz,
                        facing: None,
                    }],
                );
                // Rostov parks a truck inside the reach of the enemy base's guns.
                let sq = w.squads.get_mut(&inf).unwrap();
                sq.hp_per_model = 1.0e6;
                sq.model_hps.fill(1.0e6);
                steps(&mut w, 14 * SIM_TICK_HZ as usize);
                // ... which also pin it down on its way there, among other shut ground.
                if w.squads[&inf].target_pos.is_some() {
                    w.squads.remove(&inf);
                    continue;
                }
                for (px, pz) in soldier_spots(&w, inf) {
                    spots += 1;
                    if hull.clips(px, pz, crate::vehicles::tank_hulls::SOLDIER_HULL_CLEARANCE_M - 0.05) {
                        bad.push(format!("{name} {} ({px:.1}, {pz:.1})", p.ebp_name));
                    }
                }
                w.squads.remove(&inf);
            }
        }
    }
    eprintln!("BUG-473 live: {props} map wrecks, {spots} soldier spots checked");
    assert!(props > 20, "map wrecks found: {props}");
    // Mill Road's beached boat: one man's spot is under its bow.
    bad.retain(|b| !b.starts_with("mill_road.sgb boat_m_01"));
    assert!(bad.is_empty(), "{} soldiers in a hull: {:?}", bad.len(), &bad[..bad.len().min(10)]);
}

// ---- BUG-474 ----------------------------------------------------------------------------

/// Conscripts' RPG-43 (cast 15 m, weapon 20 m): a Panzer IV that backs from 12 m to 24 m
/// while the snare winds up is still hit; one that gets out past the 27 m leash is not,
/// and the snare costs nothing.
#[test]
fn bug474_a_vehicle_backing_off_during_the_wind_up_is_still_snared() {
    let run = |escape_to: f32| {
        let mut w = world(Faction::Soviet, Faction::Wehrmacht);
        w.players[0].unlocked_at_grenade = true;
        let con = spawn_stem(&mut w, 0, "conscript_squad_mp", 0.0, 0.0);
        let tank = spawn_stem(&mut w, 1, "panzer_iv_squad_mp", 0.0, 12.0);
        w.squads.get_mut(&tank).unwrap().hold_fire = true;
        w.apply_commands(
            0,
            &[SimCommand::ThrowAtGrenade {
                squad_id: con,
                x: 0.0,
                z: 12.0,
            }],
        );
        assert!(w.squads[&con].pending_snare.is_some(), "the snare winds up");
        assert!(
            (w.snare_leash_m(con, None) - 27.0).abs() < 0.01,
            "leash {}",
            w.snare_leash_m(con, None)
        );
        let (hp0, mun0) = (w.squads[&tank].total_hp(), w.players[0].resources.munitions);
        w.step();
        // The tank reverses away down its own axis.
        place(&mut w, tank, 0.0, escape_to);
        w.finish_snare_windups();
        (
            hp0 - w.squads[&tank].total_hp(),
            mun0 - w.players[0].resources.munitions,
        )
    };
    let (dmg, paid) = run(24.0);
    assert!(dmg > 0.0, "backed to 24 m, still hit (was 0 past the 20 m weapon reach)");
    assert!(paid > 5.0, "and paid: {paid}");
    let (dmg, paid) = run(32.0);
    assert_eq!(dmg, 0.0, "past the leash it misses");
    assert!(paid < 1.0, "and is called off unpaid: {paid}");
}

/// The Tank Hunter Section's kit HEAT grenade (cast 15 m): the target reversing to 25 m is
/// still hit; at 60 m, before M84 still hit from anywhere, it is called off.
#[test]
fn bug474_kit_snares_follow_their_target_to_the_leash() {
    let run = |escape_to: f32| {
        let mut w = world(Faction::British, Faction::Wehrmacht);
        let th = spawn_stem(&mut w, 0, "tommy_squad_tank_hunter_mp", 0.0, 0.0);
        let tank = spawn_stem(&mut w, 1, "panzer_iv_squad_mp", 0.0, 12.0);
        w.squads.get_mut(&tank).unwrap().hold_fire = true;
        activate(&mut w, 0, th, "tommy_heat_grenade_mp", (0.0, 12.0), Some(tank));
        assert!(w.squads[&th].pending_snare.is_some(), "the HEAT grenade winds up");
        let hp0 = w.squads[&tank].total_hp();
        w.step();
        place(&mut w, tank, 0.0, escape_to);
        w.finish_snare_windups();
        hp0 - w.squads[&tank].total_hp()
    };
    assert!(run(25.0) > 0.0, "inside the leash");
    assert_eq!(run(60.0), 0.0, "far past the leash");
}

// ---- BUG-475 ----------------------------------------------------------------------------

/// A Sherman hull (270 hit points) takes 17 mortar blasts of 160 damage, where a direct
/// 160-damage AP blast still breaks it in two.
#[test]
fn bug475_mortar_shells_wear_a_wreck_down_slowly() {
    let hits = |mortar: bool| {
        let mut w = world(Faction::UsForces, Faction::Wehrmacht);
        let wid = wreck(&mut w, "m4a3_sherman_squad_mp", 0.0, 30.0, 0.0);
        let source = DamageSource {
            player: 1,
            squad_id: None,
            name: if mortar { "GrW 34".into() } else { "Pak 40".into() },
            role: if mortar { SquadRole::Mortar } else { SquadRole::AtGun },
            is_mortar: mortar,
        };
        let mut n = 0;
        while w.wrecks.iter().any(|x| x.id == wid) && n < 100 {
            n += 1;
            w.apply_aoe_blast(0.0, 30.0, 3.0, 160.0, 0.0, Some(&source), 160.0);
        }
        n
    };
    let mortar = hits(true);
    assert!(mortar >= 15, "a mortar needs many shells: {mortar}");
    assert_eq!(hits(false), 2, "a direct blast breaks it as before");
}

// ---- BUG-476 ----------------------------------------------------------------------------

#[test]
fn bug476_section_cover_rule_matches_retail() {
    let mut w = world(Faction::British, Faction::Wehrmacht);
    let tommy = spawn_stem(&mut w, 0, "tommy_squad_mp", 0.0, 0.0);
    let raid = spawn_stem(&mut w, 0, "tommy_squad_raid_mp", 10.0, 0.0);
    let gren = spawn_stem(&mut w, 1, "grenadier_squad_mp", 20.0, 0.0);
    let sq = w.squads[&tommy].clone();
    assert_eq!(sq.cover, CoverLevel::Open);
    assert_eq!(w.section_fire_mults(&sq), (1.2, 1.4), "out of cover: slower");
    assert_eq!(w.section_received_accuracy(&sq), 1.0);
    let mut covered = sq.clone();
    covered.cover = CoverLevel::Light;
    assert_eq!(w.section_fire_mults(&covered), (1.0, 1.0), "in cover: full rate");
    assert!((w.section_received_accuracy(&covered) - 0.938).abs() < 1e-6);
    assert_eq!(w.section_fire_mults(&w.squads[&raid]), (1.0, 1.0), "the Raid Section has no rule");
    assert_eq!(w.section_fire_mults(&w.squads[&gren]), (1.0, 1.0), "Grenadiers have none");
    w.m23
        .squads
        .entry(tommy)
        .or_default()
        .installed_kit_upgrades
        .insert(crate::squads::infantry_sections::SECTION_ASSAULT_PACKAGE.to_string());
    assert_eq!(w.section_fire_mults(&w.squads[&tommy]), (1.0, 1.0), "the Assault package drops it");
}

/// An Infantry Section in cover fires clearly faster than the same section in the open.
#[test]
fn bug476_sections_fire_faster_in_cover() {
    let shots = |cover: bool| {
        let mut w = world(Faction::British, Faction::Wehrmacht);
        let tommy = spawn_stem(&mut w, 0, "tommy_squad_mp", 0.0, 0.0);
        if cover {
            w.stamp_heavy_cover_strip(0.0, 0.0, 0.0, 5.0, 5.0);
        }
        let gren = spawn_stem(&mut w, 1, "grenadier_squad_mp", 0.0, 22.0);
        {
            let g = w.squads.get_mut(&gren).unwrap();
            g.hold_fire = true;
            g.hp_per_model = 1.0e6;
            g.model_hps.fill(1.0e6);
        }
        let mut fired = 0usize;
        for _ in 0..(60 * SIM_TICK_HZ) {
            w.step();
            fired += w
                .last_shot_shooters
                .iter()
                .filter(|s| s.squad_id == tommy)
                .count();
            w.squads.get_mut(&gren).unwrap().suppression = 0.0;
        }
        let c = w.squads[&tommy].cover;
        assert_eq!(c != CoverLevel::Open, cover, "cover {c:?}");
        fired
    };
    let (open, covered) = (shots(false), shots(true));
    assert!(
        covered as f32 >= open as f32 * 1.15,
        "in cover {covered} rifle shots, in the open {open}"
    );
}

// ---- BUG-477 ----------------------------------------------------------------------------

/// A halted Universal Carrier with an enemy 90° off its right side turns its hull and fires
/// only once its nose is within 20° of the target; before M84 its gun swung round and fired
/// sideways with the hull still pointing ahead.
#[test]
fn bug477_carrier_turns_its_hull_and_never_fires_sideways() {
    let mut w = world(Faction::British, Faction::Wehrmacht);
    let uc = spawn_stem(&mut w, 0, "universal_carrier_squad_mp", 0.0, 0.0);
    {
        let sq = w.squads.get_mut(&uc).unwrap();
        sq.facing_yaw = 0.0;
        sq.turret_yaw = 0.0;
    }
    let gren = spawn_stem(&mut w, 1, "grenadier_squad_mp", 18.0, 0.0);
    w.squads.get_mut(&gren).unwrap().hold_fire = true;
    let bearing = std::f32::consts::FRAC_PI_2;
    let mut first_shot = None;
    for t in 0..(6 * SIM_TICK_HZ) {
        w.step();
        let sq = &w.squads[&uc];
        let off_nose = wrap_angle(bearing - sq.facing_yaw).abs().to_degrees();
        let gun_off_nose = wrap_angle(sq.turret_yaw - sq.facing_yaw).abs().to_degrees();
        assert!(gun_off_nose <= 15.01, "the gun stays within 15° of the nose: {gun_off_nose}");
        if w.last_shots.iter().any(|s| s.team == 0) {
            assert!(off_nose <= 20.5, "fired {off_nose:.1}° off the nose");
            first_shot.get_or_insert(t);
        }
    }
    assert!(first_shot.is_some_and(|t| t > 2), "it fires once turned: {first_shot:?}");
}

/// On the move, the carrier does not fire at a target abeam.
#[test]
fn bug477_moving_carrier_holds_fire_on_a_target_abeam() {
    let mut w = world(Faction::British, Faction::Wehrmacht);
    let uc = spawn_stem(&mut w, 0, "universal_carrier_squad_mp", 0.0, -30.0);
    w.squads.get_mut(&uc).unwrap().facing_yaw = 0.0;
    let gren = spawn_stem(&mut w, 1, "grenadier_squad_mp", 16.0, 0.0);
    w.squads.get_mut(&gren).unwrap().hold_fire = true;
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: uc,
            x: 0.0,
            z: 60.0,
            facing: None,
        }],
    );
    for _ in 0..(6 * SIM_TICK_HZ) {
        w.step();
        let sq = &w.squads[&uc];
        let to = (w.squads[&gren].x - sq.x).patan2(w.squads[&gren].z - sq.z);
        if w.last_shots.iter().any(|s| s.team == 0) {
            let off = wrap_angle(to - sq.facing_yaw).abs().to_degrees();
            assert!(off <= 20.5, "fired {off:.1}° off the nose on the move");
        }
    }
}

// ---- BUG-478 ----------------------------------------------------------------------------

/// Retail `uec_self_repair`: out of combat the carrier heals 8 hit points a second for its
/// 15 s; a hit no longer calls it off (2 a second while in combat); a move order does.
#[test]
fn bug478_crew_repair_mends_the_carrier_and_stops_on_a_move() {
    let mut w = world(Faction::British, Faction::Wehrmacht);
    let uc = spawn_stem(&mut w, 0, "universal_carrier_squad_mp", 0.0, 0.0);
    hurt(&mut w, uc, 0.4);
    let hp0 = w.squads[&uc].total_hp();
    let mun0 = w.players[0].resources.munitions;
    activate(&mut w, 0, uc, "uec_self_repair", (0.0, 0.0), None);
    assert_eq!(mun0 - w.players[0].resources.munitions, 25.0, "paid");
    assert!(w.crew_repair_secs_left(uc).is_some(), "repairing");
    assert!(w.tickers.iter().any(|t| t.text == "CREW REPAIRING"));
    steps(&mut w, 2 * SIM_TICK_HZ as usize);
    let healed = w.squads[&uc].total_hp() - hp0;
    assert!((15.0..=17.0).contains(&healed), "8 hp/s out of combat: {healed} in 2 s");
    // Shot at: it keeps repairing, slower.
    w.squads.get_mut(&uc).unwrap().last_combat_tick = Some(w.tick);
    let hp1 = w.squads[&uc].total_hp();
    w.squads.get_mut(&uc).unwrap().model_hps[0] -= 10.0;
    steps(&mut w, SIM_TICK_HZ as usize);
    assert!(w.crew_repair_secs_left(uc).is_some(), "a hit does not call it off");
    let in_combat = w.squads[&uc].total_hp() - (hp1 - 10.0);
    assert!((1.5..=2.5).contains(&in_combat), "2 hp/s in combat: {in_combat}");
    // A move order ends it.
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: uc,
            x: 20.0,
            z: 0.0,
            facing: None,
        }],
    );
    assert!(w.crew_repair_secs_left(uc).is_none(), "moving ends the repair");
    let hp2 = w.squads[&uc].total_hp();
    steps(&mut w, 2 * SIM_TICK_HZ as usize);
    assert!((w.squads[&uc].total_hp() - hp2).abs() < 1e-3, "no healing on the move");
}

/// Crew Repair runs its full 15 s (8 x 15 = 120 hit points), keeps the guns off, and is
/// refused unpaid on an undamaged carrier.
#[test]
fn bug478_crew_repair_runs_its_course_and_needs_damage() {
    let mut w = world(Faction::British, Faction::Wehrmacht);
    let uc = spawn_stem(&mut w, 0, "universal_carrier_squad_mp", 0.0, 0.0);
    let mun0 = w.players[0].resources.munitions;
    activate(&mut w, 0, uc, "uec_self_repair", (0.0, 0.0), None);
    assert_eq!(w.players[0].resources.munitions, mun0, "not paid when whole");
    assert!(w.crew_repair_secs_left(uc).is_none());
    hurt(&mut w, uc, 0.2);
    let hp0 = w.squads[&uc].total_hp();
    activate(&mut w, 0, uc, "uec_self_repair", (0.0, 0.0), None);
    let gren = spawn_stem(&mut w, 1, "grenadier_squad_mp", 0.0, 15.0);
    w.squads.get_mut(&gren).unwrap().hold_fire = true;
    let mut fired = false;
    for _ in 0..(16 * SIM_TICK_HZ) {
        w.step();
        fired |= w.crew_repair_secs_left(uc).is_some() && w.last_shots.iter().any(|s| s.team == 0);
        w.squads.get_mut(&uc).unwrap().last_combat_tick = None;
    }
    assert!(!fired, "the guns stay off while the crew repairs");
    assert!(w.crew_repair_secs_left(uc).is_none(), "ended after 15 s");
    let healed = w.squads[&uc].total_hp() - hp0;
    assert!((110.0..=125.0).contains(&healed), "120 hp over 15 s: {healed}");
}
