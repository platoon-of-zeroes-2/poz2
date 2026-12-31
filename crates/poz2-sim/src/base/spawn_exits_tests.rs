//! Milestone 85 gates: what a base trains gets out of it, or into it by road (BUG-497 to
//! BUG-500).
use poz2_map::portable_math::PortableMath;
use crate::movement::infantry_gait_tests::{gap, go, homeward, live_world, men, stand, steps, world};
use crate::*;
use crate::base::spawn_exits::comes_by_road;
use crate::match_play::match_metrics::{raise_whole_base, way_out_audit};

/// Have the building of `player` that trains `role` finish one, as the production step does.
fn train(w: &mut SimWorld, player: PlayerId, role: SquadRole) -> (SquadId, Building) {
    let kind = SimWorld::required_building_for_role(w.players[player as usize].faction, role);
    let own = |w: &SimWorld, kind| {
        w.buildings
            .iter()
            .position(|b| b.owner == player && b.kind == kind && b.is_complete())
    };
    let i = own(w, kind)
        .or_else(|| own(w, BuildingKind::Hq))
        .expect("a building");
    w.buildings[i].production_queue.push(ProductionItem {
        role,
        remaining_secs: 0.0,
        total_secs: 1.0,
        popcap: 0,
        variant: None,
        retail_sbps: None,
    });
    let before = w.squads.clone();
    w.step();
    let id = *w
        .squads
        .keys()
        .find(|id| !before.contains_key(id))
        .expect("trained");
    (id, w.buildings[i].clone())
}

/// Every unit each base building of the installed game trains comes by road here exactly when
/// it does there (`spawner_ext/spawn_items/*/spawn_at_map_entry_point`).
#[test]
fn live_bug499_units_come_by_road_or_by_the_door_as_in_retail() {
    let Some(lv) = combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    fn items(t: &poz2_rgd::RgdTable, out: &mut Vec<(String, bool)>) {
        let squad = t.get("squad").and_then(|v| v.as_str());
        let road = t.get("spawn_at_map_entry_point").and_then(|v| v.as_bool());
        if let (Some(squad), Some(road)) = (squad, road) {
            let stem = squad.rsplit(['/', '\\']).next().unwrap_or(squad);
            out.push((stem.to_string(), road));
        }
        for e in &t.entries {
            if let Some(sub) = e.value.as_table() {
                items(sub, out);
            }
        }
    }
    let (mut checked, mut by_road, mut wrong) = (0, 0, Vec::new());
    let mut paths: Vec<&String> = lv
        .ebps
        .values()
        .filter(|p| p.contains("/buildings/base_building/") && p.ends_with("_mp.rgd"))
        .collect();
    paths.sort();
    for path in paths {
        let file = lv.rgd(path);
        let mut found = Vec::new();
        if let Some(t) = file.root.get("spawner_ext").and_then(|v| v.as_table()) {
            items(t, &mut found);
        }
        for (stem, road) in found {
            let Some(bp) = lv.try_blueprint(&stem) else {
                continue;
            };
            checked += 1;
            by_road += usize::from(road);
            if comes_by_road(bp.role, &stem) != road {
                wrong.push(format!("{stem} ({:?}) of {path}: retail {road}", bp.role));
            }
        }
    }
    assert!(
        checked >= 80 && by_road >= 45,
        "{checked} units, {by_road} by road"
    );
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A rifle squad walks out of the door of its building and forms up before it; an anti-tank
/// gun comes in at the map's edge and is brought to the building.
#[test]
fn bug499_infantry_comes_out_of_the_door_and_guns_come_by_road() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let (id, hq) = train(&mut w, 0, SquadRole::LineInfantry);
    let sq = &w.squads[&id];
    let ahead = |p: (f32, f32)| (p.0 - hq.x) * hq.yaw.psin() + (p.1 - hq.z) * hq.yaw.pcos();
    let rim = building_obstacle_radius(hq.kind);
    assert!(
        ahead((sq.x, sq.z)) > rim + 1.0,
        "it stands before the building"
    );
    assert!(
        wrap_angle(sq.facing_yaw - hq.yaw).abs() < 0.01,
        "and looks away from it"
    );
    for m in men(&w, id) {
        assert!(
            (rim..rim + 4.0).contains(&ahead(m)),
            "a man starts at the door: {m:?}"
        );
    }
    let before = men(&w, id);
    steps(&mut w, 24);
    let strode = before
        .iter()
        .zip(men(&w, id))
        .filter(|(a, b)| gap(**a, *b) > 0.8);
    assert!(strode.count() >= 3, "and walks to his place");

    let (gun, post) = train(&mut w, 0, SquadRole::AtGun);
    assert!(
        w.is_entering_battlefield(&w.squads[&gun]),
        "it comes in at the edge"
    );
    for _ in 0..90 * SIM_TICK_HZ {
        w.step();
    }
    let sq = &w.squads[&gun];
    let off = gap((sq.x, sq.z), (post.x, post.z)) - building_obstacle_radius(post.kind);
    assert!(off < 14.0, "the gun is {off:.1} m from its building");
    assert!(sq.target_pos.is_none(), "and stands");
}

/// A fence along the map's edge held whoever came in across it: the squad ran on the spot,
/// deaf to orders, for the rest of the match, and its men wandered off.
#[test]
fn bug499_a_fence_along_the_edge_does_not_hold_what_comes_in() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let (ex, ez) = w.offmap_entry_point(0);
    // Across the way in, a metre outside the entry point, and closed ground behind it.
    let (nx, nz) = if ex.abs() / w.playable_width > ez.abs() / w.playable_height {
        (ex.signum(), 0.0)
    } else {
        (0.0, ez.signum())
    };
    w.nav.set_foot_walls(vec![crate::pathing::FootWall {
        entity_id: 1,
        x: ex + nx * 1.5,
        z: ez + nz * 1.5,
        tangent_x: nz.abs(),
        tangent_z: nx.abs(),
        half_len: 30.0,
        half_depth: 0.2,
        vaultable: false,
        breakable: false,
    }]);
    for role in [SquadRole::LineInfantry, SquadRole::AtGun] {
        let id = w.spawn_squad(0, role).expect("spawn");
        w.route_offmap_infantry_arrival(id, 0, ex - nx * 30.0, ez - nz * 30.0);
        let mut far = 0.0f32;
        for _ in 0..12 * SIM_TICK_HZ {
            w.step();
            let sq = &w.squads[&id];
            far = men(&w, id)
                .iter()
                .fold(far, |f, m| f.max(gap(*m, (sq.x, sq.z))));
        }
        let sq = &w.squads[&id];
        assert!(!w.is_entering_battlefield(sq), "{role:?}: still coming in");
        let inside = (ex - sq.x) * nx + (ez - sq.z) * nz;
        assert!(inside > 8.0, "{role:?}: {inside:.1} m inside the edge");
        assert!(far < 7.0, "{role:?}: a man {far:.1} m from his squad");
        assert!(
            men(&w, id)
                .iter()
                .all(|m| (ex - m.0) * nx + (ez - m.1) * nz > 0.0),
            "{role:?}: all of its men are in"
        );
    }
}

/// What comes in from off the map comes at one pace. It stood at its entry for a tick, or two
/// where that was shut, and set off into the map with two steps at once.
#[test]
fn bug601_what_comes_in_comes_at_one_pace() {
    for shut in [false, true] {
        for role in [
            SquadRole::LineInfantry,
            SquadRole::ScoutVehicle,
            SquadRole::LightTank,
        ] {
            let what = format!("{role:?}, shut: {shut}");
            let mut w = world(Faction::Soviet, Faction::Wehrmacht);
            let (ex, ez) = w.offmap_entry_point(0);
            if shut {
                w.nav.set_obstacle_rect(ex, ez, 3.0, 3.0, 0.0, true);
            }
            let id = w.spawn_squad(0, role).expect("spawn");
            let len = ex.phypot(ez);
            let goal = (ex - ex / len * 60.0, ez - ez / len * 60.0);
            if w.squads[&id].role.is_vehicle() {
                w.route_offmap_vehicle_arrival(id, 0, goal.0, goal.1);
            } else {
                w.route_offmap_infantry_arrival(id, 0, goal.0, goal.1);
            }
            let step = w.squads[&id].speed * SIM_DT;
            let at = |w: &SimWorld| (w.squads[&id].x, w.squads[&id].z);
            let mut inside = 0;
            for t in 0..5 * SIM_TICK_HZ {
                let (from, stood) = (at(&w), men(&w, id));
                w.step();
                let went = gap(from, at(&w));
                assert!(went < 1.05 * step, "{what}: {went:.2} m in tick {t}");
                if inside < 2 {
                    assert!(went > 0.7 * step, "{what}: {went:.2} m in tick {t}");
                }
                let strode = stood.iter().zip(men(&w, id)).map(|(a, b)| gap(*a, b));
                let most = strode.fold(0.0, f32::max);
                assert!(most < 2.2 * step, "{what}: a man {most:.2} m in tick {t}");
                inside += u32::from(!w.is_entering_battlefield(&w.squads[&id]));
            }
            assert!(inside > 0, "{what}: still coming in");
        }
    }
}

/// Everything a full base trains comes to it and gets out of it again: a sample of the audit
/// `poz2 movement-bench --homecoming <army> --full-base` runs over all ranked maps. Before
/// Milestone 85 308 of 19,264 never did: cars and tanks in a gap narrower than themselves, a
/// Captain between his post and the headquarters.
#[test]
fn live_bug498_everyone_gets_out_of_a_full_base() {
    let Some(lv) = combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    for (map, army) in [
        ("2p_crossing_in_the_woods", Faction::UsForces),
        ("nexus.sgb", Faction::Wehrmacht),
        ("4p_moscow_outskirts_fall_frontline", Faction::Soviet),
    ] {
        let mut w = live_world(&lv, map, 42, |_| army);
        w.squads.clear();
        w.step();
        for p in 0..w.players.len() {
            raise_whole_base(&mut w, p as PlayerId);
        }
        let r = way_out_audit(&mut w);
        assert!(
            r.tried as usize >= 13 * w.players.len(),
            "{map}: {} squads",
            r.tried
        );
        assert_eq!(r.home, r.tried, "{map}: {:#?}", r.cases);
    }
}

/// A lane between two rows of wire, 1.3 m wide and half a cell off the grid: the grid finds
/// no step along it, and a squad that got there ended its retreat between them.
#[test]
fn live_bug497_a_squad_walks_out_of_a_lane_between_two_rows_of_wire() {
    let Some(lv) = combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let mut w = live_world(&lv, "8p_redball_express", 42, |_| Faction::Soviet);
    w.squads.clear();
    w.step();
    let from = (176.2, -75.2);
    let near = |p: &PlayerState| gap((p.hq_x, p.hq_z), from);
    let pid = w
        .players
        .iter()
        .min_by(|a, b| near(a).total_cmp(&near(b)))
        .map(|p| p.id)
        .unwrap();
    let took = homeward(&mut w, pid, from).expect("home from between the wires");
    assert!(took < 24.0, "{took:.1} s");
}

/// A car with its nose in a step of a slanting wall, one cell thick, and its way behind it
/// backs out. It looked for the wall 2 m ahead only, past the corner, and pushed at it for good.
#[test]
fn bug525_a_car_nose_in_against_a_corner_backs_out() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let (ix, iz) = w.nav.cell_at(0.1, 0.1);
    let (cx, cz) = w.nav.cell_center(ix, iz);
    let half = (w.nav.cell_center(ix + 1, iz).0 - cx) / 2.0;
    for k in 0..7 {
        let (x, z) = w.nav.cell_center(ix + 3 - k, iz + k - 3);
        w.nav.set_obstacle_disc(x, z, half * 0.3, true);
    }
    for turn in [0.0f32, 0.12, -0.12] {
        // Beside one cell and below the next, pointed so that it would cut across the corner.
        let yaw = std::f32::consts::FRAC_PI_4 + turn;
        let at = (cx - half - 0.05, cz + half - 0.7);
        assert!(!w.nav.is_blocked_world(at.0, at.1));
        let ahead = (at.0 + yaw.psin() * 2.0, at.1 + yaw.pcos() * 2.0);
        assert!(!w.nav.is_blocked_world(ahead.0, ahead.1), "past the corner");
        let car = stand(&mut w, 0, SquadRole::ScoutVehicle, at, yaw);
        go(&mut w, car, cx - 45.0, cz - 45.0, None);
        steps(&mut w, 12 * SIM_TICK_HZ as usize);
        let sq = &w.squads[&car];
        let went = gap((sq.x, sq.z), at);
        assert!(went > 18.0, "turned by {turn}: {went:.1} m on its way");
        w.squads.remove(&car);
    }
}

/// A car at speed whose next waypoint lies inside its turning circle slows down for it. It
/// drove round and round it, 20 m across, and never got there.
#[test]
fn bug500_a_car_slows_down_for_a_waypoint_it_would_circle() {
    for side in [1.0f32, -1.0] {
        let mut w = world(Faction::Soviet, Faction::Wehrmacht);
        let car = stand(
            &mut w,
            0,
            SquadRole::ScoutVehicle,
            (-30.0 * side, -30.0),
            0.0,
        );
        go(&mut w, car, -30.0 * side, 60.0, None);
        for _ in 0..40 {
            w.step();
        }
        let sq = w.squads.get_mut(&car).unwrap();
        assert!(sq.cur_speed > 0.8 * sq.speed, "at speed");
        let here = (sq.x, sq.z);
        let turn = (here.0 + 8.0 * side, here.1);
        sq.waypoints = vec![turn, (here.0 + 8.0 * side, here.1 - 40.0)];
        sq.target_pos = Some(turn);
        // A wall before the point after that one, or it would drive straight on to there.
        w.nav.set_obstacle_rect(here.0, here.1 - 25.0, 30.0, 1.0, 0.0, true);
        let took = (0..12 * SIM_TICK_HZ)
            .find(|_| {
                w.step();
                gap((w.squads[&car].x, w.squads[&car].z), turn) < 2.5
            })
            .expect("it gets to its waypoint");
        assert!(took < 7 * SIM_TICK_HZ, "after {took} ticks");
    }
}
