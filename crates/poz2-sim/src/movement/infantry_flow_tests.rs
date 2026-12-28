//! Milestone 80 track 2 gates (BUG-456 to BUG-460).
use poz2_map::portable_math::PortableMath;
use crate::*;
use crate::battlefield_terrain::TerrainBlastKind;
use poz2_map::{CrushTier, PlacedEntity, ScenarioMap};

fn add_prop(map: &mut ScenarioMap, stem: &str, x: f32, z: f32) -> u32 {
    let id = 8000 + map.placed_entities.len() as u32;
    map.placed_entities.push(PlacedEntity {
        id,
        ebp_name: stem.into(),
        basis_x: [1.0, 0.0, 0.0],
        basis_y: [0.0, 1.0, 0.0],
        basis_z: [0.0, 0.0, 1.0],
        pos: [x, 0.0, z],
    });
    id
}

fn world_on(map: ScenarioMap) -> SimWorld {
    world_of(map, Faction::Soviet, Faction::Wehrmacht)
}

fn world_of(map: ScenarioMap, f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        map,
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 80,
            players: vec![(0, f0), (1, f1)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.popcap_max = 500;
    }
    w
}

// ---------------------------------------------------------------------------------------
// BUG-460: tree clumps and standalone trees
// ---------------------------------------------------------------------------------------

/// Every clump blueprint closes its whole box to every hull, survives shells and a
/// demolition charge, is never crushed and goes on hiding what is behind it.
#[test]
fn bug460_dense_tree_clumps_are_indestructible_and_block_vehicles_and_sight() {
    for stem in [
        "grove_pine_l_01",
        "grove_birch_l_01",
        "pine_grove_thick_01",
        "grove_l_02",
        "grove_simple_01",
        "grove_s_cluster_spring",
    ] {
        let mut map = gameplay_tests::test_map(false);
        let id = add_prop(&mut map, stem, 30.0, 0.0);
        let f = poz2_map::dense_clump_footprint(&map.placed_entities[0]).expect(stem);
        let mut w = world_on(map);
        let agents = [
            NavAgent::Infantry,
            NavAgent::Wheeled,
            NavAgent::LightTracked,
            NavAgent::Tracked,
            NavAgent::tracked_for(CrushTier::Heavy),
        ];
        let closed = |w: &SimWorld| {
            for (a, d) in [(0.0f32, 0.0f32), (0.7, 0.6), (-0.7, -0.6)] {
                let x = f.x + f.tangent_x * a * f.half_len - f.tangent_z * d * f.half_depth;
                let z = f.z + f.tangent_z * a * f.half_len + f.tangent_x * d * f.half_depth;
                for agent in &agents {
                    assert!(
                        w.nav.is_blocked_world_for(x, z, *agent),
                        "{stem}: {agent:?} walks into the wood at ({x:.1}, {z:.1})"
                    );
                }
            }
        };
        closed(&w);
        for _ in 0..30 {
            w.terrain_blast(f.x, f.z, 6.0, 400.0, TerrainBlastKind::Explosive, None);
        }
        w.terrain_blast(f.x, f.z, 6.0, 400.0, TerrainBlastKind::Demolition, None);
        assert!(w.crush_props_under(f.x, f.z, CrushTier::Heavy).is_empty());
        assert!(!w.destroyed_props.contains(&id), "{stem} fell");
        closed(&w);
        assert!(
            w.sight_blocker_between(f.x, f.z - 20.0, f.x, f.z + 20.0),
            "{stem} no longer hides what is behind it"
        );
    }
}

/// A standalone tree keeps its retail tier: a heavy tank drives it flat, a car does not.
#[test]
fn bug460_standalone_trees_stay_crushable_by_heavy_tanks() {
    for stem in [
        "pine_s_russia_01_summer",
        "oak_s_ardennes_01_summer",
        "birch_s_01_summer",
    ] {
        let mut map = gameplay_tests::test_map(false);
        let id = add_prop(&mut map, stem, 30.0, 0.0);
        let class = poz2_map::classify_cover_prop(stem, None).expect("a cover prop");
        assert!(class.destructible, "{stem}");
        let (crush_tier, hp) = poz2_map::crush_profile_for_prop(stem, None);
        map.cover.objects.push(poz2_map::CoverObject {
            entity_id: id,
            x: 30.0,
            z: 0.0,
            half_len: class.half_len,
            half_depth: class.half_depth,
            level: class.level,
            crush_tier,
            hp,
            max_hp: hp,
            ..Default::default()
        });
        let mut w = world_on(map);
        assert!(
            !w.nav
                .is_blocked_world_for(30.0, 0.0, NavAgent::tracked_for(CrushTier::Heavy))
        );
        assert!(
            w.nav.is_blocked_world_for(30.0, 0.0, NavAgent::Wheeled),
            "{stem}"
        );
        assert!(w.crush_props_under(30.0, 0.0, CrushTier::Light).is_empty());
        assert_eq!(
            w.crush_props_under(30.0, 0.0, CrushTier::Heavy),
            vec![id],
            "{stem}"
        );
        assert!(w.destroyed_props.contains(&id));
    }
}

/// The installed game agrees: every clump blueprint closes land to all three crush classes
/// and blocks sight and shots always, with the box the sim uses.
#[test]
fn live_bug460_clump_boxes_are_retails() {
    use poz2_rgd::{RgdFile, RgdValue};
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let mut seen = 0;
    for e in lv.vfs.iter() {
        let p = e.vfs_path.as_str();
        if !p.starts_with("attrib/ebps/environment/") || !p.ends_with(".rgd") {
            continue;
        }
        let Some(prop) = poz2_map::dense_clump_prop(p) else {
            continue;
        };
        let rgd = RgdFile::parse(&lv.vfs.read(p).unwrap()).unwrap();
        let flag = |k: &[&str]| matches!(rgd.root.get_path(k), Some(RgdValue::Bool(true)));
        let num = |k: &[&str]| match rgd.root.get_path(k) {
            Some(RgdValue::Float(v)) => *v,
            _ => 0.0,
        };
        for k in ["land", "light_crush", "medium_crush", "heavy_crush"] {
            assert!(flag(&["impass_ext", k]), "{p}: {k}");
        }
        assert!(
            flag(&["line_of_sight_ext", "is_shot_blocking"]),
            "{p}: shots"
        );
        let simbox = |a: &str, b: &str| num(&["entity_blueprint_ext", "simbox", a, b]);
        for (got, want) in [
            (prop.half_x, simbox("scale", "x")),
            (prop.half_z, simbox("scale", "z")),
            (prop.off_x, simbox("offset", "x")),
            (prop.off_z, simbox("offset", "z")),
        ] {
            assert!((got - want).abs() < 2e-3, "{p}: {got} vs {want}");
        }
        seen += 1;
    }
    assert!(seen >= 20, "clump blueprints checked: {seen}");
}

// ---------------------------------------------------------------------------------------
// BUG-459: base emplacements on all 44 maps
// ---------------------------------------------------------------------------------------

/// `map` with every start taken, the British on every seat, and what its bases lack.
fn base_gaps(map: ScenarioMap, name: &str, faction: Faction) -> (usize, Vec<String>) {
    let starts = map.team_starting_positions();
    let n = starts[0].len().min(starts[1].len());
    let players: Vec<(u8, Faction)> = (0..n * 2).map(|i| ((i % 2) as u8, faction)).collect();
    let mut w = SimWorld::from_map_with_setup(
        map,
        ArmyStatsDb::defaults(),
        &MatchSetup { seed: 80, players },
    );
    w.refresh_sight_block_cache();
    let mut gaps = Vec::new();
    for p in &w.players {
        let own = w.outer_base_defenses(p.id);
        if own < crate::base::base_bunkers::MIN_BASE_DEFENSES {
            gaps.push(format!("{name} player {}: {own} emplacement(s)", p.id));
        }
        let markers = w.map.authored_base_defenses_near(p.hq_x, p.hq_z);
        for b in w
            .buildings
            .iter()
            .filter(|b| b.owner == p.id && b.kind == BuildingKind::BaseBunker)
        {
            if markers.iter().any(|m| dist_sq(m.x, m.z, b.x, b.z) < 0.01) {
                continue;
            }
            if w.map.water_class_at(b.x, b.z) != poz2_map::WaterDepthClass::Dry {
                gaps.push(format!("{name} player {}: emplacement in water", p.id));
            }
            if w.map.impass.as_ref().is_some_and(|im| {
                !im.is_passable_world(b.x, b.z, w.playable_width, w.playable_height)
            }) {
                gaps.push(format!(
                    "{name} player {}: emplacement on closed ground",
                    p.id
                ));
            }
        }
        let approaches = w.base_approaches(p.id);
        if approaches.is_empty() {
            gaps.push(format!("{name} player {}: no way in found", p.id));
        }
        for a in approaches
            .iter()
            .filter(|a| !w.base_approach_covered(p.id, a))
        {
            gaps.push(format!(
                "{name} player {}: nothing guards the way in at {:?} ({} routes)",
                p.id, a.gate, a.routes
            ));
        }
        // The base is not walled in: every enemy HQ is still a drive away.
        for e in w.players.iter().filter(|e| e.team != p.team) {
            let path = w
                .nav
                .find_path_for(p.hq_x, p.hq_z, e.hq_x, e.hq_z, NavAgent::Tracked);
            if path
                .last()
                .is_none_or(|l| dist_sq(l.0, l.1, e.hq_x, e.hq_z) > 25.0 * 25.0)
            {
                gaps.push(format!(
                    "{name} player {}: no road to player {}",
                    p.id, e.id
                ));
            }
        }
    }
    (w.players.len(), gaps)
}

/// A base whose only marker looks away from the front gets an emplacement on the way in.
#[test]
fn bug459_a_base_with_one_marker_gets_a_second_emplacement_facing_the_way_in() {
    let mut map = gameplay_tests::test_map(false);
    map.vfs_base = "data/scenarios/mp/m80_one_marker".into();
    // The start is at (-80, 0); the marker stands behind it, facing off the map.
    let id = add_prop(&mut map, poz2_map::BASE_DEFENSE_MARKER, -100.0, 18.0);
    map.placed_entities[0].basis_z = [-1.0, 0.0, 0.0];
    map.placed_entities[0].basis_x = [0.0, 0.0, 1.0];
    assert_eq!(map.authored_base_defenses().len(), 1, "marker {id}");
    let mut w = world_of(map, Faction::British, Faction::Wehrmacht);
    w.refresh_sight_block_cache();
    let p = w.players[0].clone();
    assert!(w.outer_base_defenses(0) >= 2);
    let approaches = w.base_approaches(0);
    assert!(!approaches.is_empty());
    assert!(approaches.iter().all(|a| w.base_approach_covered(0, a)));
    let added = w
        .buildings
        .iter()
        .find(|b| b.owner == 0 && b.kind == BuildingKind::BaseBunker && b.x > p.hq_x)
        .expect("an emplacement in front of the HQ");
    assert!(
        added.yaw.psin() > 0.5,
        "it faces the front, yaw {}",
        added.yaw
    );
}

/// Every start of the 44 ranked maps has two or more emplacements, one of which fires on
/// each main way into the base.
#[test]
fn live_bug459_every_base_on_all_44_maps_is_guarded() {
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let pool: Vec<_> = poz2_map::scan_official_mp_maps(&lv.vfs, None)
        .into_iter()
        .filter(|m| m.is_automatch())
        .collect();
    assert_eq!(pool.len(), 44);
    let (mut bases, mut gaps) = (0, Vec::new());
    for m in &pool {
        let map = ScenarioMap::load_from_vfs(&lv.vfs, &m.scenario_path).expect("load map");
        let name = m.scenario_path.rsplit('/').next().unwrap_or("");
        let (n, g) = base_gaps(map, name, Faction::British);
        bases += n;
        gaps.extend(g);
    }
    assert!(gaps.is_empty(), "{bases} bases: {gaps:#?}");
    assert_eq!(bases, 224, "bases audited");
}

/// Crossing in the Woods, both layouts, every army: the 4-player one authors a single
/// marker for two of its starts.
#[test]
fn live_bug459_crossing_in_the_woods_bases_are_guarded_on_every_spawn() {
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    for (query, starts) in [
        ("2p_crossing_in_the_woods.sgb", 2),
        ("4p_crossing_in_the_woods.sgb", 4),
    ] {
        let map = ScenarioMap::load_from_vfs(&lv.vfs, query).expect(query);
        if starts == 4 {
            let single = map
                .starting_positions()
                .iter()
                .filter(|s| map.authored_base_defenses_near(s.0, s.1).len() == 1)
                .count();
            assert_eq!(single, 2, "starts with one authored marker");
        }
        for f in [
            Faction::British,
            Faction::Soviet,
            Faction::UsForces,
            Faction::Wehrmacht,
            Faction::Okw,
        ] {
            let (n, gaps) = base_gaps(map.clone(), query, f);
            assert_eq!(n, starts);
            assert!(gaps.is_empty(), "{f:?}: {gaps:#?}");
        }
    }
}

// ---------------------------------------------------------------------------------------
// BUG-457: a human's army is played at the top level
// ---------------------------------------------------------------------------------------

/// Whatever level a seat's controller was built with, it plays a taken-over human army at
/// level 20; a computer seat and a human at the keyboard change nothing.
#[test]
fn bug457_takeover_always_plays_at_the_top_level() {
    use crate::ai::TacticalAiController;
    assert_eq!(crate::ai_capture_discipline::AI_TAKEOVER_LEVEL, 20);
    for built in [1u8, 10, 13, 20] {
        let mut w = world_on(gameplay_tests::test_map(false));
        let mut ai = TacticalAiController::new_with_level(0, built);
        ai.decide(&w.observe(0));
        assert_eq!(ai.level(), AiLevel(built), "nobody took over");
        w.set_ai_takeover(0, true);
        assert!(w.observe(0).m80.ai_takeover && !w.observe(1).m80.ai_takeover);
        w.step();
        ai.decide(&w.observe(0));
        assert_eq!(ai.level(), AiLevel(20), "built at {built}");
        assert_eq!(ai.skill(), AiLevel(20).skill());
    }
    // The caller-paced controller of an unlevelled seat too.
    let mut w = world_on(gameplay_tests::test_map(false));
    let mut ai = TacticalAiController::new("AI-0 Tactical", 0.8);
    w.set_ai_takeover(0, true);
    ai.decide(&w.observe(0));
    assert_eq!(ai.level(), AiLevel(20));
    // A computer player keeps the level the lobby gave it.
    let mut w = world_on(gameplay_tests::test_map(false));
    w.set_computer_players([1]);
    w.set_ai_takeover(1, true);
    let mut ai = TacticalAiController::new_with_level(1, 7);
    ai.decide(&w.observe(1));
    assert_eq!(ai.level(), AiLevel(7));
}

// ---------------------------------------------------------------------------------------
// BUG-458: captures, close range in the open, idle squads
// ---------------------------------------------------------------------------------------

/// The test map with a second flag, one squad a side and nothing else on it.
fn duel(mine: Faction, role: SquadRole, theirs: Faction, foe: SquadRole) -> (SimWorld, u32, u32) {
    let mut w = world_of(gameplay_tests::test_map(false), mine, theirs);
    let a = w.spawn_squad(0, role).unwrap();
    let b = w.spawn_squad(1, foe).unwrap();
    w.squads.retain(|id, _| *id == a || *id == b);
    for p in &mut w.players {
        p.resources = Resources::default();
    }
    (w, a, b)
}

fn put_at(w: &mut SimWorld, id: u32, x: f32, z: f32) {
    let s = w.squads.get_mut(&id).unwrap();
    (s.x, s.z) = (x, z);
    s.waypoints.clear();
    s.target_pos = None;
}

fn brain(w: &SimWorld, level: u8) -> crate::ai::TacticalAiController {
    let map = w.map();
    crate::ai::TacticalAiController::new_with_level(0, level).with_map_cover(
        map.cover.clone(),
        map.info.playable_width,
        map.info.playable_height,
    )
}

fn drive(w: &mut SimWorld, ai: &mut crate::ai::TacticalAiController) -> Vec<SimCommand> {
    let cmds = ai.decide(&w.observe(0));
    w.apply_commands(0, &cmds);
    w.step();
    cmds
}

/// Tommies at 62% of a neutral flag stay until it is theirs, at every level, with other
/// flags free to take.
#[test]
fn bug458_nobody_walks_off_a_point_at_62_percent() {
    for level in [1u8, 5, 10, 13, 16, 20] {
        let (mut w, me, foe) = duel(
            Faction::British,
            SquadRole::LineInfantry,
            Faction::Wehrmacht,
            SquadRole::LineInfantry,
        );
        w.squads.remove(&foe);
        let mut near = w.points[0].clone();
        near.id = 900;
        near.x += 35.0;
        near.owner_team = None;
        near.capture_progress = 0.0;
        w.points.push(near);
        let p = &mut w.points[0];
        (p.owner_team, p.capture_progress) = (None, 0.62);
        let (px, pz, pid) = (p.x, p.z, p.id);
        put_at(&mut w, me, px + 5.0, pz + 2.0);
        let mut ai = brain(&w, level);
        let mut taken_at = None;
        for tick in 0..30 * SIM_TICK_HZ {
            drive(&mut w, &mut ai);
            let pt = w.points.iter().find(|p| p.id == pid).unwrap();
            if point_fully_held_by(pt, 0) {
                taken_at = Some(tick);
                break;
            }
            assert!(
                squad_in_capture_circle(&w.squads[&me], px, pz),
                "level {level} left at {:.0}%",
                pt.capture_progress * 100.0
            );
        }
        assert!(taken_at.is_some(), "level {level} never finished");
        // And then it does go on to the next one.
        let mut went = false;
        for _ in 0..40 * SIM_TICK_HZ {
            drive(&mut w, &mut ai);
            went |= !squad_in_capture_circle(&w.squads[&me], px, pz);
        }
        assert!(went, "level {level} stands on a point it has");
    }
}

/// Pioneers rush the Tommies on the flag: they stay on it and shoot them.
#[test]
fn bug458_a_rushed_squad_on_a_point_stays_and_shoots_the_rusher() {
    for level in [10u8, 20] {
        let (mut w, me, foe) = duel(
            Faction::British,
            SquadRole::LineInfantry,
            Faction::Wehrmacht,
            SquadRole::Pioneer,
        );
        let p = &mut w.points[0];
        (p.owner_team, p.capture_progress) = (None, 0.62);
        let (px, pz) = (p.x, p.z);
        put_at(&mut w, me, px, pz);
        put_at(&mut w, foe, px + 24.0, pz);
        w.apply_commands(
            1,
            &[SimCommand::AttackSquad {
                squad_id: foe,
                target_id: me,
            }],
        );
        let mut ai = brain(&w, level);
        let mut aimed = false;
        for _ in 0..12 * SIM_TICK_HZ {
            drive(&mut w, &mut ai);
            let Some(s) = w.squads.get(&me) else { break };
            if s.retreating || s.hp_ratio() < 0.35 || s.suppression >= 0.5 {
                break;
            }
            aimed |= s.order == OrderKind::AttackSquad(foe);
            assert!(
                squad_in_capture_circle(s, px, pz),
                "level {level} walked off"
            );
            if !w.squads.contains_key(&foe) {
                break;
            }
        }
        assert!(aimed, "level {level} never turned on the rushers");
    }
}

/// A dying squad, and one with a shell coming in, may still leave the point.
#[test]
fn bug458_mortal_danger_lifts_the_hold() {
    let (mut w, me, _) = duel(
        Faction::British,
        SquadRole::LineInfantry,
        Faction::Wehrmacht,
        SquadRole::LineInfantry,
    );
    let (px, pz) = (w.points[0].x, w.points[0].z);
    (w.points[0].owner_team, w.points[0].capture_progress) = (None, 0.62);
    put_at(&mut w, me, px, pz);
    let mut obs = w.observe(0);
    assert_eq!(crate::ai_capture_discipline::holders(&obs), vec![(me, w.points[0].id)]);
    let mut hurt = obs.clone();
    hurt.own_squads[0].hp_ratio = 0.2;
    assert!(crate::ai_capture_discipline::holders(&hurt).is_empty());
    obs.incoming_hazards.push(ObservedHazard {
        x: px + 2.0,
        z: pz,
        from_x: 0.0,
        from_z: 0.0,
        radius: 6.0,
        secs_left: 2.0,
        satchel: false,
    });
    assert!(crate::ai_capture_discipline::holders(&obs).is_empty());
}

/// Engineers and submachine gunners in the open 30 m from Grenadiers are told at once to
/// close in, to get into cover, or to get out of range.
#[test]
fn bug458_engineers_do_not_trade_fire_in_the_open() {
    for (faction, role) in [
        (Faction::Soviet, SquadRole::Pioneer),
        (Faction::British, SquadRole::Pioneer),
        (Faction::UsForces, SquadRole::Pioneer),
        (Faction::Okw, SquadRole::Pioneer),
    ] {
        for wall in [false, true] {
            let (mut w, me, foe) = duel(faction, role, Faction::Wehrmacht, SquadRole::LineInfantry);
            // The points are the enemy's and far from both.
            for p in &mut w.points {
                (p.owner_team, p.capture_progress) = (Some(0), 1.0);
            }
            put_at(&mut w, me, -30.0, -40.0);
            put_at(&mut w, foe, 0.0, -40.0);
            if wall {
                w.map_mut().cover.objects.push(poz2_map::CoverObject {
                    entity_id: 77,
                    x: -38.0,
                    z: -46.0,
                    tangent_x: 0.0,
                    tangent_z: 1.0,
                    normal_x: 1.0,
                    normal_z: 0.0,
                    half_len: 3.0,
                    half_depth: 0.4,
                    level: 2,
                    ..Default::default()
                });
            }
            let mut ai = brain(&w, 20);
            let mut open_at_range = 0;
            let mut last = 0.0;
            for tick in 0..14 * SIM_TICK_HZ {
                drive(&mut w, &mut ai);
                let (Some(a), Some(b)) = (w.squads.get(&me), w.squads.get(&foe)) else {
                    break;
                };
                if a.retreating {
                    break;
                }
                last = dist_sq(a.x, a.z, b.x, b.z).sqrt();
                let standing = a.target_pos.is_none();
                if tick > 8
                    && standing
                    && a.cover == CoverLevel::Open
                    && (16.0..35.0).contains(&last)
                {
                    open_at_range += 1;
                }
            }
            assert!(
                open_at_range <= SIM_TICK_HZ,
                "{faction:?} wall {wall}: {open_at_range} ticks in the open at rifle range, now {last:.0} m off"
            );
        }
    }
}

/// With every flag taken, or every flag somebody else's errand, no squad on foot stands
/// idle in the open for long.
#[test]
fn bug458_no_squad_stands_idle_in_the_road() {
    for held in [false, true] {
        let mut w = world_on(gameplay_tests::test_map(false));
        w.squads.clear();
        for p in &mut w.players {
            p.resources = Resources::default();
        }
        // A road: the whole field is negative cover, one wall by the flag aside.
        w.map_mut().cover.cells.fill(3);
        let (px, pz) = (w.points[0].x, w.points[0].z);
        for k in 0..3 {
            w.map_mut().cover.objects.push(poz2_map::CoverObject {
                entity_id: 80 + k,
                x: px + 8.0 * k as f32 - 8.0,
                z: pz + 12.0,
                tangent_x: 1.0,
                tangent_z: 0.0,
                normal_x: 0.0,
                normal_z: 1.0,
                half_len: 3.0,
                half_depth: 0.4,
                level: 2,
                ..Default::default()
            });
        }
        for p in &mut w.points {
            (p.owner_team, p.capture_progress) = if held { (Some(0), 1.0) } else { (None, 0.0) };
        }
        let ids: Vec<u32> = (0..3)
            .map(|k| {
                let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
                put_at(&mut w, id, px - 45.0, pz - 20.0 + 14.0 * k as f32);
                id
            })
            .collect();
        let mut ai = brain(&w, 13);
        let mut idle = BTreeMap::new();
        for _ in 0..40 * SIM_TICK_HZ {
            drive(&mut w, &mut ai);
            let obs = w.observe(0);
            for s in &obs.own_squads {
                let taking = obs.m80.capturing.iter().any(|c| c.squad == s.id);
                let n: &mut u32 = idle.entry(s.id).or_default();
                let loafing = s.idle && s.cover == CoverLevel::Open && !taking;
                *n = if loafing { *n + 1 } else { 0 };
                assert!(
                    *n <= 6 * SIM_TICK_HZ,
                    "held {held}: squad {} idle in the open at ({:.0}, {:.0})",
                    s.id,
                    s.x,
                    s.z
                );
            }
        }
        assert!(idle.len() >= ids.len());
    }
}
