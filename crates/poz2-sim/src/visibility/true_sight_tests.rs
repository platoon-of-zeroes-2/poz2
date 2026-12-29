//! BUG-286: thick hedges, tall props and houses hide what stands behind them.
use poz2_map::portable_math::PortableMath;
use crate::*;
use crate::combat::veterancy_and_ballistics_tests::live;
use crate::vehicles::bulletins_and_crush_tests::{add_prop, clear_field, field, world};
use poz2_rgd::RgdValue;

const LANE: f32 = 40.0;

/// Own HQs, points and buildings see too: only the squads count here.
fn only_squads(w: &mut SimWorld) {
    w.buildings.clear();
    w.points.clear();
    w.fow_lingers.clear();
    for p in &mut w.players {
        (p.hq_x, p.hq_z) = (5000.0, 5000.0);
    }
}

/// A Soviet squad at `(LANE, -15)` and a German one at `(LANE, 15)`.
fn facing_pair(w: &mut SimWorld) -> (SquadId, SquadId) {
    let a = field(w, 0, "conscript_squad_mp", LANE, -15.0);
    let b = field(w, 1, "grenadier_squad_mp", LANE, 15.0);
    clear_field(w, &[a, b]);
    only_squads(w);
    w.refresh_sight_block_cache();
    (a, b)
}

fn with_props(props: &[(&str, f32, f32)]) -> SimWorld {
    let mut map = gameplay_tests::test_map(false);
    for (stem, x, z) in props {
        add_prop(&mut map, stem, *x, *z);
    }
    SimWorld::from_map_with_setup(
        map,
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 7001,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
    )
}

fn add_house(w: &mut SimWorld, x: f32, z: f32) -> u32 {
    let id = 900 + w.world_buildings.len() as u32;
    w.world_buildings.push(WorldBuilding {
        id,
        entity_id: 80_000 + id,
        x,
        z,
        radius: 6.0,
        hp: 1000.0,
        max_hp: 1000.0,
        occupants: Vec::new(),
        destroyed: false,
        num_slots: 24,
        num_squad_slots: 4,
        percent_unload_on_death: 0.0,
        breached_faces: 0,
        half_w: 6.0,
        half_d: 4.0,
        footprint_yaw: 0.0,
        door_markers: Vec::new(),
        window_markers: Vec::new(),
        breach_markers: Vec::new(),
        broken_windows: 0,
    });
    id
}

#[test]
fn bug286_a_thick_hedge_hides_a_squad_until_it_is_flanked() {
    for stem in [
        "wild_hedge_01",
        "movement_blocker_sight_shot_block",
        "line_of_sight_blocker",
        "container_l_01",
    ] {
        let mut w = with_props(&[(stem, LANE, 0.0)]);
        let (a, b) = facing_pair(&mut w);
        assert!(!w.is_squad_visible_to_team(b, 0), "{stem}: seen through");
        assert!(
            !w.is_squad_visible_to_team(a, 1),
            "{stem}: seen through from behind"
        );
        assert!(
            !w.is_point_visible_to_team(0, LANE, 15.0),
            "{stem}: the fog agrees"
        );
        // The near side of the hedge stays in sight.
        assert!(w.is_point_visible_to_team(0, LANE, -8.0));
        // Walk round it.
        gameplay_tests::place(&mut w, a, LANE + 18.0, 10.0);
        assert!(w.is_squad_visible_to_team(b, 0), "{stem}: flanked");
        assert!(
            w.is_squad_visible_to_team(a, 1),
            "{stem}: and seen flanking"
        );
    }
}

#[test]
fn bug286_low_cover_is_seen_over() {
    for stem in [
        "sandbag_wall_01",
        "movement_blocker",
        "movement_blocker_shot_block_only",
    ] {
        let mut w = with_props(&[(stem, LANE, 0.0)]);
        let (_, b) = facing_pair(&mut w);
        assert!(w.is_squad_visible_to_team(b, 0), "{stem} hid the squad");
    }
}

#[test]
fn bug286_a_house_hides_a_squad_but_its_garrison_sees_out() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let house = add_house(&mut w, LANE, 0.0);
    let (a, b) = facing_pair(&mut w);
    assert!(!w.is_squad_visible_to_team(b, 0), "seen through the house");
    // From a window the squad looks over its own walls, and is seen in them.
    w.squads.get_mut(&a).unwrap().garrisoned_in = Some(house);
    gameplay_tests::place(&mut w, a, LANE, 0.0);
    w.squads.get_mut(&a).unwrap().garrisoned_in = Some(house);
    assert!(w.is_squad_visible_to_team(b, 0), "the garrison sees out");
    assert!(w.is_squad_visible_to_team(a, 1), "the garrison is seen");
    // A collapsed house hides nothing, at once and after the cache is rebuilt.
    w.squads.get_mut(&a).unwrap().garrisoned_in = None;
    gameplay_tests::place(&mut w, a, LANE, -15.0);
    assert!(!w.is_squad_visible_to_team(b, 0));
    w.collapse_world_building(house, None);
    assert!(w.is_squad_visible_to_team(b, 0), "rubble is seen over");
    w.refresh_sight_block_cache();
    assert!(w.is_squad_visible_to_team(b, 0));
}

#[test]
fn bug286_a_felled_hedge_opens_the_view_and_recon_looks_from_above() {
    let mut w = with_props(&[("wild_hedge_01", LANE, 0.0)]);
    let (_, b) = facing_pair(&mut w);
    assert_eq!(w.sight_blockers().len(), 1);
    let before = w.sight_blockers_revision();
    w.recon_reveals.push(ReconReveal {
        team: 0,
        x: LANE,
        z: 0.0,
        radius: 30.0,
        remaining_secs: 10.0,
    });
    assert!(
        w.is_squad_visible_to_team(b, 0),
        "recon sees over the hedge"
    );
    w.recon_reveals.clear();
    assert!(!w.is_squad_visible_to_team(b, 0));
    let hedge = w.map.placed_entities.last().unwrap().id;
    w.destroyed_props.insert(hedge);
    assert!(w.is_squad_visible_to_team(b, 0), "the same tick");
    w.refresh_sight_block_cache();
    assert!(w.sight_blockers().is_empty());
    assert_ne!(w.sight_blockers_revision(), before);
    assert!(w.is_squad_visible_to_team(b, 0));
}

/// Nobody opens fire on a squad the hedge hides, and both do once one walks round.
#[test]
fn bug286_hidden_squads_hold_fire_until_they_see_each_other() {
    let mut w = with_props(&[
        ("line_of_sight_blocker", LANE, 0.0),
        ("line_of_sight_blocker", LANE - 1.0, 0.0),
        ("line_of_sight_blocker", LANE + 1.0, 0.0),
    ]);
    let (a, b) = facing_pair(&mut w);
    for _ in 0..6 * SIM_TICK_HZ {
        for id in [a, b] {
            let s = w.squads.get_mut(&id).unwrap();
            (s.target_pos, s.order) = (None, OrderKind::None);
        }
        w.step();
    }
    let hp = |w: &SimWorld, id: SquadId| {
        w.squads
            .get(&id)
            .map_or(0.0, |s| s.model_hps.iter().sum::<f32>())
    };
    let (ha, hb) = (hp(&w, a), hp(&w, b));
    assert_eq!(
        (w.squads[&a].models, w.squads[&b].models),
        (w.squads[&a].max_models, w.squads[&b].max_models)
    );
    gameplay_tests::place(&mut w, a, LANE + 18.0, 10.0);
    for _ in 0..20 * SIM_TICK_HZ {
        w.step();
    }
    assert!(
        hp(&w, a) < ha || hp(&w, b) < hb,
        "the flank opens the firefight"
    );
}

/// Both sight tables against the installed game: every environment and gameplay blueprint
/// that blocks sight is listed with its box, and no other is.
#[test]
fn live_bug286_sight_tables_match_the_archive() {
    let Some(l) = live() else { return };
    let mut want = std::collections::BTreeMap::new();
    let mut open = std::collections::BTreeSet::new();
    for e in l.vfs.iter() {
        let p = e.vfs_path.as_str();
        let stem = p
            .rsplit('/')
            .next()
            .unwrap_or("")
            .trim_end_matches(".rgd")
            .to_ascii_lowercase();
        if !p.ends_with(".rgd")
            || !(p.starts_with("attrib/ebps/environment/")
                || p.starts_with("attrib/ebps/gameplay/"))
        {
            continue;
        }
        let root = l.rgd(p).root;
        let Some(los) = root.get("line_of_sight_ext").and_then(RgdValue::as_table) else {
            continue;
        };
        let never = los
            .get("does_block_line_of_sight")
            .and_then(RgdValue::as_str)
            == Some("Never");
        if root.get("hold_ext").is_some_and(|h| h.as_table().is_some()) {
            if never {
                open.insert(stem);
            }
            continue;
        }
        if never || stem.contains("smoke") {
            continue;
        }
        let f = |path: &[&str]| {
            root.get_path(path)
                .and_then(RgdValue::as_f32)
                .unwrap_or(0.0)
        };
        let own = los.get("use_blocking_box").and_then(RgdValue::as_bool) == Some(true);
        let (hx, hz) = if own {
            (
                f(&["line_of_sight_ext", "blocking_box", "x"]),
                f(&["line_of_sight_ext", "blocking_box", "z"]),
            )
        } else {
            let b = ["entity_blueprint_ext", "simbox", "scale"];
            (f(&[b[0], b[1], b[2], "x"]), f(&[b[0], b[1], b[2], "z"]))
        };
        if hx >= 0.05 && hz >= 0.05 {
            let o = ["entity_blueprint_ext", "simbox", "offset"];
            want.insert(
                stem,
                [
                    hx,
                    hz,
                    f(&[o[0], o[1], o[2], "x"]),
                    f(&[o[0], o[1], o[2], "z"]),
                ],
            );
        }
    }
    assert_eq!(
        poz2_map::RETAIL_HOUSES_SEEN_THROUGH
            .iter()
            .map(|s| s.to_string())
            .collect::<std::collections::BTreeSet<_>>(),
        open
    );
    let have: std::collections::BTreeMap<String, [f32; 4]> = poz2_map::RETAIL_SIGHT_BLOCKERS
        .iter()
        .map(|r| (r.0.to_string(), [r.1, r.2, r.3, r.4]))
        .collect();
    assert_eq!(
        have.keys().collect::<Vec<_>>(),
        want.keys().collect::<Vec<_>>()
    );
    for (stem, row) in &want {
        let h = have[stem];
        assert!(
            h.iter().zip(row).all(|(a, b)| (a - b).abs() < 0.001),
            "{stem}: {h:?} vs {row:?}"
        );
    }
}

/// On real maps: a squad either side of a house or thick hedge does not see the other, and
/// does once it stands clear; and the test stays cheap on the busiest maps.
#[test]
fn live_bug286_real_maps_hide_squads_behind_their_houses_and_hedges() {
    let Some(l) = live() else { return };
    for map_name in [
        "(2-4)_langres/langres",
        "6p_hill_400",
        "8p_coh2_city_17_spring_frontline",
    ] {
        let map = ScenarioMap::load_from_vfs(&l.vfs, map_name)
            .unwrap_or_else(|e| panic!("{map_name}: {e:?}"));
        let mut w = SimWorld::from_map_with_setup(
            map,
            l.db.clone(),
            &MatchSetup {
                seed: 7,
                players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
            },
        );
        let a = field(&mut w, 0, "conscript_squad_mp", 0.0, 0.0);
        let b = field(&mut w, 1, "grenadier_squad_mp", 0.0, 0.0);
        clear_field(&mut w, &[a, b]);
        only_squads(&mut w);
        w.refresh_sight_block_cache();
        let houses = w.world_buildings.iter().filter(|h| !h.destroyed).count();
        let blockers = w.sight_blockers();
        assert!(
            blockers.len() > 20,
            "{map_name}: {} blockers",
            blockers.len()
        );
        let mut hidden = 0;
        for s in blockers
            .iter()
            .filter(|s| s.half_len.max(s.half_depth) > 1.5)
        {
            // Across the box's thin side.
            let (nx, nz, d) = if s.half_len < s.half_depth {
                (s.tangent_x, s.tangent_z, s.half_len)
            } else {
                (-s.tangent_z, s.tangent_x, s.half_depth)
            };
            let r = d + 6.0;
            gameplay_tests::place(&mut w, a, s.x - nx * r, s.z - nz * r);
            gameplay_tests::place(&mut w, b, s.x + nx * r, s.z + nz * r);
            assert!(
                !w.is_squad_visible_to_team(b, 0),
                "{map_name}: entity {} at ({:.0}, {:.0}) is seen through",
                s.entity_id,
                s.x,
                s.z
            );
            // Same side: nothing between them now.
            gameplay_tests::place(&mut w, b, s.x - nx * (r + 0.5), s.z - nz * (r + 0.5));
            hidden += usize::from(w.is_squad_visible_to_team(b, 0));
        }
        assert!(
            hidden > 20,
            "{map_name}: only {hidden} blockers checked both ways"
        );
        let start = std::time::Instant::now();
        let mut blocked = 0usize;
        let reach = w.map.info.playable_width * 0.5;
        for i in 0..20_000u32 {
            let t = i as f32 / 20_000.0;
            let (x, z) = ((t * 97.0).psin() * reach, (t * 61.0).pcos() * reach);
            blocked += usize::from(w.terrain_blocks_sight(
                x,
                z,
                x + 35.0 * (i as f32).psin(),
                z + 35.0 * (i as f32).pcos(),
            ));
        }
        let per = start.elapsed().as_secs_f64() * 1e6 / 20_000.0;
        println!(
            "{map_name}: {houses} houses, {} blockers, {blocked}/20000 rays cut, {per:.2} us a ray",
            blockers.len()
        );
    }
}
