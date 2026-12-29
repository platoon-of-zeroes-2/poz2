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
// BUG-459: base emplacements on all ranked maps
// ---------------------------------------------------------------------------------------

/// `map` with every start taken by `faction`.
fn full_house(map: ScenarioMap, faction: Faction) -> SimWorld {
    let starts = map.team_starting_positions();
    let n = starts[0].len().min(starts[1].len());
    let players: Vec<(u8, Faction)> = (0..n * 2).map(|i| ((i % 2) as u8, faction)).collect();
    let mut w = SimWorld::from_map_with_setup(
        map,
        ArmyStatsDb::defaults(),
        &MatchSetup { seed: 80, players },
    );
    w.refresh_sight_block_cache();
    w
}

/// `map` with every start taken by `faction`, and what its bases lack.
fn base_gaps(map: ScenarioMap, name: &str, faction: Faction) -> (usize, Vec<String>) {
    let w = full_house(map, faction);
    let mut gaps = Vec::new();
    for p in &w.players {
        // A side whose emplacements the map author placed is guarded as retail guards it;
        // only the ones the sim lays out itself have to cover every way in.
        let authored = w.players.iter().filter(|a| a.team == p.team).any(|a| {
            !w.map.authored_base_defenses_near(a.hq_x, a.hq_z).is_empty()
        });
        let own = w.outer_base_defenses(p.id);
        if !authored && own < crate::base::base_bunkers::MIN_BASE_DEFENSES {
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
            .filter(|a| !authored && !w.base_approach_covered(p.id, a))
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

/// A side with a marker keeps to it, even one that looks away from the front; a side with
/// none gets emplacements on its ways in.
#[test]
fn issue88_only_a_side_without_markers_gets_added_emplacements() {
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
    let own: Vec<&PlacedBuilding> = emplacements(&w).filter(|b| b.owner == 0).collect();
    assert_eq!(own.len(), 1);
    assert!(own[0].x < p.hq_x && own[0].yaw.psin() < -0.9, "on its marker");
    assert!(w.outer_base_defenses(1) >= 2);
    let approaches = w.base_approaches(1);
    assert!(!approaches.is_empty());
    assert!(approaches.iter().all(|a| w.base_approach_covered(1, a)));
}

/// The emplacements that guard bases, without the pillboxes inside a US Forces ring.
fn emplacements(w: &SimWorld) -> impl Iterator<Item = &PlacedBuilding> {
    w.buildings
        .iter()
        .filter(|b| b.kind == BuildingKind::BaseBunker && !w.m79_is_usf_inner_pillbox(b))
}

/// One of the two nests retail's own base stamp stands in the gates of a US Forces ring.
fn stamped_nest(w: &SimWorld, b: &PlacedBuilding) -> bool {
    use crate::base::usf_base::{USF_INNER_PILLBOX_SITES, USF_STAMPED_PILLBOXES};
    let p = &w.players[b.owner as usize];
    let (fx, fz) = w.base_front(b.owner).psin_cos();
    let (dx, dz) = (b.x - p.hq_x, b.z - p.hq_z);
    let at = (dx * fz - dz * fx, dx * fx + dz * fz);
    w.m79_is_usf_inner_pillbox(b)
        && USF_INNER_PILLBOX_SITES[..USF_STAMPED_PILLBOXES]
            .iter()
            .any(|s| dist_sq(s.0, s.1, at.0, at.1) < 0.01)
}

/// Allied emplacements of `w` that overlap one another or an HQ, or aim into each other.
fn crowded_emplacements(w: &SimWorld) -> Vec<String> {
    let r = |k| building_obstacle_radius(k);
    let mut found = Vec::new();
    for (i, a) in w.buildings.iter().enumerate() {
        for b in &w.buildings[i + 1..] {
            let pair = [a.kind, b.kind];
            if a.team != b.team
                || !pair.contains(&BuildingKind::BaseBunker)
                || !pair.iter().all(|k| matches!(k, BuildingKind::BaseBunker | BuildingKind::Hq))
            {
                continue;
            }
            let gap = dist_sq(a.x, a.z, b.x, b.z).sqrt();
            if gap < r(a.kind) + r(b.kind) - 1e-3 {
                found.push(format!("{} and {} overlap at {gap:.2} m", a.id, b.id));
            }
            // Retail's stamp puts a US nest where some markers look: that is its layout.
            if pair == [BuildingKind::BaseBunker; 2]
                && !stamped_nest(w, a)
                && !stamped_nest(w, b)
                && crate::base::base_bunkers::emplacements_face_each_other(
                    (a.x, a.z, a.yaw),
                    (b.x, b.z, b.yaw),
                )
            {
                found.push(format!("{} and {} aim into each other", a.id, b.id));
            }
        }
    }
    found
}

#[test]
fn issue88_a_facing_pair_is_two_that_aim_into_each_other() {
    use crate::base::base_bunkers::emplacements_face_each_other as facing;
    let half = std::f32::consts::FRAC_PI_2;
    let a = (0.0, 0.0, half);
    assert!(facing(a, (8.0, 0.0, -half)), "nose to nose");
    assert!(facing(a, (8.0, 2.0, -half - 0.3)));
    assert!(!facing(a, (8.0, 0.0, half)), "one behind the other");
    assert!(!facing((0.0, 0.0, -half), (8.0, 0.0, half)), "back to back");
    assert!(!facing(a, (8.0, 0.0, 0.0)), "at right angles");
    assert!(!facing(a, (25.0, 0.0, -half)), "too far off to matter");
}

/// Two HQs side by side on a map with no markers: what the sim adds keeps its distance.
#[test]
fn issue88_added_emplacements_of_neighbours_keep_apart() {
    use crate::base::base_bunkers::{ADDED_DEFENSE_HQ_GAP_M, ADDED_DEFENSE_SPACING_M};
    let mut map = gameplay_tests::test_map(false);
    map.vfs_base = "data/scenarios/mp/issue88_no_markers".into();
    map.info.points.retain(|p| p.ebp_name != "starting_position");
    for (owner_id, x, y) in [(0, -80.0, -18.0), (1, -80.0, 18.0), (2, 80.0, -18.0), (3, 80.0, 18.0)] {
        map.info.points.push(poz2_map::MapPoint {
            x,
            y,
            owner_id,
            ebp_name: "starting_position".into(),
        });
    }
    let players = (0..4u8).map(|i| (i % 2, Faction::British)).collect();
    let w = SimWorld::from_map_with_setup(
        map,
        ArmyStatsDb::defaults(),
        &MatchSetup { seed: 88, players },
    );
    assert!(emplacements(&w).count() >= 2);
    assert_eq!(crowded_emplacements(&w), Vec::<String>::new());
    let all: Vec<&PlacedBuilding> = emplacements(&w).collect();
    for (i, a) in all.iter().enumerate() {
        for b in all[i + 1..].iter().filter(|b| b.team == a.team) {
            assert!(dist_sq(a.x, a.z, b.x, b.z).sqrt() >= ADDED_DEFENSE_SPACING_M - 1e-3);
        }
        for p in w.players.iter().filter(|p| p.team == a.team) {
            assert!(dist_sq(a.x, a.z, p.hq_x, p.hq_z).sqrt() >= ADDED_DEFENSE_HQ_GAP_M - 1e-3);
        }
    }
}

const ARMIES: [Faction; 5] = [
    Faction::British,
    Faction::Soviet,
    Faction::UsForces,
    Faction::Wehrmacht,
    Faction::Okw,
];

/// Road to Kharkov, 2v2: the four emplacements its author placed, two a side, and no other.
#[test]
fn live_issue88_kharkov_has_only_its_authored_emplacements() {
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let map = ScenarioMap::load_from_vfs(&lv.vfs, "4p_road_to_kharkov").expect("load map");
    let markers = map.authored_base_defenses();
    assert_eq!(markers.len(), 4);
    for f in ARMIES {
        let w = full_house(map.clone(), f);
        assert_eq!(crowded_emplacements(&w), Vec::<String>::new(), "{f:?}");
        for team in 0..2 {
            assert_eq!(emplacements(&w).filter(|b| b.team == team).count(), 2, "{f:?}");
        }
        for b in emplacements(&w) {
            assert!(
                markers.iter().any(|m| dist_sq(m.x, m.z, b.x, b.z) < 0.01
                    && wrap_angle(m.yaw - b.yaw).abs() < 1e-3),
                "{f:?}: ({:.1}, {:.1}) is on no marker",
                b.x,
                b.z
            );
        }
    }
    // A lone player gets the markers on his side of the map, whichever start he has.
    let players = vec![(0, Faction::British), (1, Faction::British)];
    let duel = SimWorld::from_map_with_setup(
        map,
        ArmyStatsDb::defaults(),
        &MatchSetup { seed: 88, players },
    );
    assert_eq!([0, 1].map(|p| duel.outer_base_defenses(p)), [2, 2]);
}

/// On every ranked map each emplacement stands on an authored marker, and none overlaps an
/// ally's or an HQ or aims into its neighbour.
#[test]
fn live_issue88_ranked_maps_have_no_overlapping_or_facing_emplacements() {
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let pool = crate::movement::solid_props_tests::ranked_pool(&lv.vfs);
    assert_eq!(pool.len(), poz2_map::RETAIL_AUTOMATCH_LINEUP.len());
    let mut found = Vec::new();
    let mut stand = [0usize; 3];
    for (path, stem, ..) in &pool {
        let map = ScenarioMap::load_from_vfs(&lv.vfs, path).expect("load map");
        let markers = map.authored_base_defenses();
        for (i, f) in [Faction::British, Faction::Okw, Faction::UsForces].into_iter().enumerate() {
            let w = full_house(map.clone(), f);
            found.extend(crowded_emplacements(&w).iter().map(|e| format!("{stem} {f:?}: {e}")));
            for b in emplacements(&w) {
                stand[i] += 1;
                if !markers.iter().any(|m| dist_sq(m.x, m.z, b.x, b.z) < 0.01) {
                    found.push(format!("{stem} {f:?}: {} is on no marker", b.id));
                }
            }
        }
    }
    assert!(found.is_empty(), "{found:#?}");
    // Of 525 markers three lie on closed ground and one overlaps its neighbour.
    assert_eq!(stand, [521; 3]);
}

/// Every start of the ranked maps has a way in, a road to every enemy, and no emplacement of
/// the sim's own on closed or flooded ground.
#[test]
fn live_bug459_every_base_on_all_ranked_maps_is_reachable() {
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let pool: Vec<_> = poz2_map::scan_official_mp_maps(&lv.vfs, None)
        .into_iter()
        .filter(|m| m.is_automatch())
        .collect();
    assert_eq!(pool.len(), poz2_map::RETAIL_AUTOMATCH_LINEUP.len());
    let (mut bases, mut gaps) = (0, Vec::new());
    for m in &pool {
        let map = ScenarioMap::load_from_vfs(&lv.vfs, &m.scenario_path).expect("load map");
        let name = m.scenario_path.rsplit('/').next().unwrap_or("");
        let (n, g) = base_gaps(map, name, Faction::British);
        bases += n;
        gaps.extend(g);
    }
    assert!(gaps.is_empty(), "{bases} bases: {gaps:#?}");
    assert_eq!(bases, 250, "bases audited");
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
        shell: false,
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
