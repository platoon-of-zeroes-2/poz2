//! Milestone 64c gates (BUG-219): retail solid map props in the passability grid.
//!
//! The `movement_blocker` boxes, map barbed wire, groves, boulders and ruins that retail
//! closes the ground under and the sim used to walk and drive through.
use poz2_map::portable_math::PortableMath;
use crate::*;
use crate::pathing::FOOT_WALL_PAD_M;
use poz2_map::{PlacedEntity, ScenarioMap};

const VEHICLES: [NavAgent; 4] = [
    NavAgent::Wheeled,
    NavAgent::LightTracked,
    NavAgent::Tracked,
    NavAgent::HeavyTracked,
];
const EVERYONE: [NavAgent; 6] = [
    NavAgent::Infantry,
    NavAgent::InfantryVaulting,
    NavAgent::Wheeled,
    NavAgent::LightTracked,
    NavAgent::Tracked,
    NavAgent::HeavyTracked,
];

/// Place `stem` at `(x, z)` with its long (blueprint x) axis along world z.
fn add_prop(map: &mut ScenarioMap, stem: &str, x: f32, z: f32) -> u32 {
    let id = 7000 + map.placed_entities.len() as u32;
    map.placed_entities.push(PlacedEntity {
        id,
        ebp_name: stem.into(),
        basis_x: [0.0, 0.0, 1.0],
        basis_y: [0.0, 1.0, 0.0],
        basis_z: [-1.0, 0.0, 0.0],
        pos: [x, 0.0, z],
    });
    id
}

/// The flat 256 m test map with a row of `pieces` `stem` props along z at `x`, centred on
/// z = 0 and laid end to end. Returns the map, the ids and the row's half length.
fn row_map(stem: &str, x: f32, pieces: usize) -> (ScenarioMap, Vec<u32>, f32) {
    let prop = poz2_map::retail_solid_prop(stem).expect("a retail solid prop");
    let mut map = gameplay_tests::test_map(false);
    let step = prop.half_x * 2.0;
    let ids = (0..pieces)
        .map(|i| {
            add_prop(
                &mut map,
                stem,
                x,
                (i as f32 - (pieces as f32 - 1.0) * 0.5) * step,
            )
        })
        .collect();
    (map, ids, step * pieces as f32 * 0.5)
}

fn world_on(map: ScenarioMap) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        map,
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 6403,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w
}

fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.target_pos = None;
    sq.waypoints.clear();
    sq.cur_speed = 0.0;
    sq.facing_yaw = 0.0;
    sq.turret_yaw = 0.0;
    sq.desired_facing = None;
}

fn squad(w: &mut SimWorld, pid: PlayerId, role: SquadRole, x: f32, z: f32) -> SquadId {
    let id = w.spawn_squad(pid, role).expect("spawned");
    put(w, id, x, z);
    id
}

fn men(w: &SimWorld, id: SquadId) -> Vec<(f32, f32)> {
    let sq = &w.squads[&id];
    sq.slot_offsets
        .iter()
        .take(sq.models as usize)
        .map(|o| (sq.x + o.0, sq.z + o.1))
        .collect()
}

fn route_len(from: (f32, f32), path: &[(f32, f32)]) -> f32 {
    let mut prev = from;
    let mut len = 0.0;
    for &q in path {
        len += dist_sq(prev.0, prev.1, q.0, q.1).sqrt();
        prev = q;
    }
    len
}

/// Every quarter metre of `from -> path` stands on ground `agent` may stand on.
fn assert_route_clear(nav: &NavGrid, from: (f32, f32), path: &[(f32, f32)], agent: NavAgent) {
    let mut prev = from;
    for &q in path {
        let len = dist_sq(prev.0, prev.1, q.0, q.1).sqrt();
        let steps = (len / 0.25).ceil().max(1.0) as usize;
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let (x, z) = (prev.0 + (q.0 - prev.0) * t, prev.1 + (q.1 - prev.1) * t);
            assert!(
                nav.solid_at(x, z).is_none() || !agent.is_infantry(),
                "{agent:?}: the route runs through a solid prop at ({x:.1}, {z:.1})"
            );
            assert!(
                !nav.is_blocked_world_for(x, z, agent),
                "{agent:?}: the route crosses blocked ground at ({x:.1}, {z:.1})"
            );
        }
        prev = q;
    }
}

/// Order `id` to `goal` and step until it stands there. Each tick the squad's centre must
/// be outside every solid prop's box and must not have stepped across one; a squad on foot
/// keeps every man out of the boxes too. Returns the ticks taken and the farthest the
/// centre strayed from z = 0.
fn travel_checked(w: &mut SimWorld, id: SquadId, goal: (f32, f32), ticks: usize) -> (usize, f32) {
    let owner = w.squads[&id].owner;
    let on_foot = w.squads[&id].nav_agent().is_infantry();
    w.apply_commands(
        owner,
        &[SimCommand::Move {
            squad_id: id,
            x: goal.0,
            z: goal.1,
            facing: None,
        }],
    );
    let mut prev = (w.squads[&id].x, w.squads[&id].z);
    let mut max_abs_z = 0.0f32;
    for tick in 0..ticks {
        w.step();
        let c = (w.squads[&id].x, w.squads[&id].z);
        max_abs_z = max_abs_z.max(c.1.abs());
        assert!(
            w.nav.solid_at(c.0, c.1).is_none(),
            "tick {tick}: the squad stands inside a solid prop at {c:?}"
        );
        if on_foot {
            assert!(
                !w.nav.foot_step_crosses(prev, c),
                "tick {tick}: the squad stepped through a solid prop, {prev:?} -> {c:?}"
            );
            for m in men(w, id) {
                assert!(
                    w.nav.solid_at(m.0, m.1).is_none(),
                    "tick {tick}: a soldier stands inside a solid prop at {m:?}"
                );
            }
        }
        prev = c;
        if dist_sq(c.0, c.1, goal.0, goal.1) <= 2.5 * 2.5 && w.squads[&id].target_pos.is_none() {
            return (tick, max_abs_z);
        }
    }
    panic!("the squad never arrived: it stands at {prev:?} for a goal at {goal:?}");
}

// =======================================================================================
// movement_blocker: stops soldiers and every vehicle
// =======================================================================================

/// Three `movement_blocker` boxes end to end across the way (28 m): the box is closed to
/// soldiers and to every vehicle class, the ground a few metres off is open, and every
/// agent's route goes round the end of the row.
#[test]
fn a_movement_blocker_stops_soldiers_and_every_vehicle() {
    let (map, ids, half) = row_map("movement_blocker", 21.0, 3);
    assert!((half - 14.031).abs() < 0.01, "three 9.35 m boxes: {half}");
    let nav = NavGrid::from_map(&map);
    assert_eq!(nav.solids().len(), 3);
    for s in nav.solids() {
        assert!(ids.contains(&s.entity_id));
        assert_eq!(
            (s.tier, s.hp),
            (CrushTier::Uncrushable, 0.0),
            "nothing crushes or blasts it"
        );
        // Blueprint x (4.677) lies along world z, blueprint z (1.387) along world x.
        assert!((s.half_len - 4.677).abs() < 1e-3 && (s.half_depth - 1.387).abs() < 1e-3);
        assert!(
            s.tangent_z.abs() > 0.999,
            "the long axis follows the placement: {s:?}"
        );
    }
    // One wall piece per solid holds soldiers out of the exact box.
    assert_eq!(nav.foot_walls().len(), 3);
    assert!(
        nav.foot_walls()
            .iter()
            .all(|p| !p.vaultable && !p.breakable)
    );
    for agent in EVERYONE {
        for z in [-12.0f32, -5.0, 0.0, 5.0, 12.0] {
            assert!(
                nav.is_blocked_world_for(21.0, z, agent),
                "{agent:?} stands in the blocker at z {z}"
            );
        }
        for (x, z) in [(15.0f32, 0.0f32), (27.0, 0.0), (21.0, 19.0), (21.0, -19.0)] {
            assert!(
                !nav.is_blocked_world_for(x, z, agent),
                "{agent:?}: open ground at ({x}, {z}) reads as blocked"
            );
        }
        let from = (11.0f32, 1.0f32);
        let path = nav.find_path_for(from.0, from.1, 31.0, 1.0, agent);
        assert!(!path.is_empty(), "{agent:?} found no way round");
        let end = *path.last().unwrap();
        assert!(
            dist_sq(end.0, end.1, 31.0, 1.0) < 9.0,
            "{agent:?}: the route ends at {end:?}"
        );
        let len = route_len(from, &path);
        // Round an end of the row: at least 2 * hypot(10, 14) m for 20 m straight.
        assert!(len > 33.0, "{agent:?} went through the row: {len:.1} m");
        assert_route_clear(&nav, from, &path, agent);
    }
    // The agent-less test (building placement, spawn spots) sees the box as solid ground.
    assert!(nav.is_blocked_world(21.0, 1.0));
    assert!(!nav.is_blocked_world(27.0, 1.0));
    assert_eq!(
        nav.solid_tier_world(21.0, 1.0),
        Some(CrushTier::Uncrushable)
    );
    assert_eq!(nav.solid_tier_world(27.0, 1.0), None);
}

/// The same row on the live sim: a rifle squad, a scout car and a T-34 ordered across it go
/// round, and nobody is ever inside a box.
#[test]
fn squads_and_tanks_walk_and_drive_round_a_row_of_movement_blockers() {
    let (map, _, half) = row_map("movement_blocker", 21.0, 3);
    for role in [
        SquadRole::LineInfantry,
        SquadRole::ScoutVehicle,
        SquadRole::LightTank,
    ] {
        let mut w = world_on(map.clone());
        let id = squad(&mut w, 0, role, 9.0, 1.0);
        let (ticks, max_abs_z) = travel_checked(&mut w, id, (33.0, 1.0), 90 * SIM_TICK_HZ as usize);
        assert!(
            max_abs_z > half - 1.0,
            "{role:?} did not go round the end of the row: strayed {max_abs_z:.1} m in {ticks} ticks"
        );
        assert_eq!(
            w.nav.solids().len(),
            3,
            "{role:?} crushed a movement blocker"
        );
        assert!(w.destroyed_props.is_empty());
    }
}

/// `movement_blocker_shot_block_only` and `movement_blocker_sight_shot_block` carry the
/// same retail `impass_ext` as the plain blocker (all three stamp `0xbe` into the compiled
/// grid): they stop movement exactly the same and differ in what they do to shots and
/// sight only.
#[test]
fn the_shot_blocking_movement_blockers_stop_movement_just_the_same() {
    let masks: Vec<Vec<bool>> = [
        "movement_blocker",
        "movement_blocker_shot_block_only",
        "movement_blocker_sight_shot_block",
    ]
    .iter()
    .map(|stem| {
        let (map, _, _) = row_map(stem, 21.0, 1);
        let nav = NavGrid::from_map(&map);
        assert_eq!(nav.solids().len(), 1, "{stem}");
        let mut mask = Vec::new();
        for agent in EVERYONE {
            for iz in -24..=24 {
                for ix in 0..=48 {
                    mask.push(nav.is_blocked_world_for(
                        9.0 + ix as f32 * 0.5,
                        iz as f32 * 0.5,
                        agent,
                    ));
                }
            }
        }
        assert!(
            mask.iter().filter(|&&b| b).count() > 6 * 40,
            "{stem} blocks next to nothing"
        );
        mask
    })
    .collect();
    assert!(
        masks[0] == masks[1],
        "the shot blocker stops movement differently from the plain one"
    );
    assert!(
        masks[0] == masks[2],
        "the sight-and-shot blocker stops movement differently from the plain one"
    );
    let plain = poz2_map::retail_solid_prop("movement_blocker").unwrap();
    let shot = poz2_map::retail_solid_prop("movement_blocker_shot_block_only").unwrap();
    let sight = poz2_map::retail_solid_prop("movement_blocker_sight_shot_block").unwrap();
    assert_eq!((plain.shot_blocking, plain.sight_blocking), (false, false));
    assert_eq!((shot.shot_blocking, shot.sight_blocking), (true, false));
    assert_eq!((sight.shot_blocking, sight.sight_blocking), (true, true));
}

// =======================================================================================
// No soldier is left behind at a box
// =======================================================================================

/// A point inside a solid prop's padded box leaves by the nearest face or end on its own
/// side of the centre line; a point in the open has nowhere to leave.
#[test]
fn a_point_inside_a_solid_prop_leaves_by_the_nearest_face_on_its_own_side() {
    let (map, _, _) = row_map("movement_blocker", 21.0, 1);
    let nav = NavGrid::from_map(&map);
    // The box lies along z: about x 19.7..22.5 (half depth 1.387), z -4.7..4.7 (half
    // length 4.677), at the blueprint's simbox offset from the placement.
    let b = nav.solids()[0];
    assert!(
        b.tangent_z.abs() > 0.999 && (b.x - 21.0).abs() < 0.2 && b.z.abs() < 0.2,
        "{b:?}"
    );
    let out = FOOT_WALL_PAD_M + 0.12;
    let west = nav
        .foot_exit_point(b.x - 0.5, 1.0, false)
        .expect("inside the box");
    assert!(
        (west.0 - (b.x - b.half_depth - out)).abs() < 1e-3 && (west.1 - 1.0).abs() < 1e-3,
        "west of the centre line leaves west: {west:?}"
    );
    let east = nav
        .foot_exit_point(b.x + 0.5, -2.0, false)
        .expect("inside the box");
    assert!(
        (east.0 - (b.x + b.half_depth + out)).abs() < 1e-3 && (east.1 + 2.0).abs() < 1e-3,
        "east of the centre line leaves east: {east:?}"
    );
    // 0.3 m from the north end, 0.9 m from the west face: out by the end, still west.
    let end = nav
        .foot_exit_point(b.x - 0.5, b.z + b.half_len - 0.3, false)
        .expect("inside the box");
    assert!(
        (end.0 - (b.x - 0.5)).abs() < 1e-3 && (end.1 - (b.z + b.half_len + out)).abs() < 1e-3,
        "{end:?}"
    );
    for p in [west, east, end] {
        assert!(
            !nav.is_blocked_world_for(p.0, p.1, NavAgent::Infantry),
            "the way out {p:?} is blocked"
        );
    }
    assert!(
        nav.foot_exit_point(17.0, 1.0, false).is_none(),
        "open ground"
    );
    assert!(
        nav.foot_exit_point(21.0, 6.0, false).is_none(),
        "past the end of the box"
    );
}

/// Where two boxes meet at a corner the nearest face of one can lie across the other's
/// centre line. From every spot inside either box of an L, walking to the way out half a
/// metre at a time never steps across a centre line and ends outside both boxes.
#[test]
fn a_soldier_in_the_corner_of_two_solid_props_walks_out_without_crossing_either() {
    let (mut map, _, _) = row_map("movement_blocker", 21.0, 1);
    // A second box along x, its west end against the first one's north end.
    map.placed_entities.push(PlacedEntity {
        id: 7100,
        ebp_name: "movement_blocker".into(),
        basis_x: [1.0, 0.0, 0.0],
        basis_y: [0.0, 1.0, 0.0],
        basis_z: [0.0, 0.0, 1.0],
        pos: [21.0 + 4.0, 0.0, 5.5],
    });
    let nav = NavGrid::from_map(&map);
    assert_eq!(nav.solids().len(), 2);
    let (mut inside, mut both) = (0, 0);
    for iz in -24..=40 {
        for ix in 0..=60 {
            let start = (18.0 + ix as f32 * 0.25, iz as f32 * 0.25);
            let boxes = nav
                .foot_walls()
                .iter()
                .filter(|w| w.contains(start.0, start.1, FOOT_WALL_PAD_M))
                .count();
            if boxes == 0 {
                assert!(
                    nav.foot_exit_point(start.0, start.1, false).is_none(),
                    "open ground at {start:?} has a way out"
                );
                continue;
            }
            inside += 1;
            both += usize::from(boxes == 2);
            let mut at = start;
            for step in 0..40 {
                let Some(out) = nav.foot_exit_point(at.0, at.1, false) else {
                    break;
                };
                let d = dist_sq(at.0, at.1, out.0, out.1).sqrt();
                let next = if d <= 0.5 {
                    out
                } else {
                    (
                        at.0 + (out.0 - at.0) / d * 0.5,
                        at.1 + (out.1 - at.1) / d * 0.5,
                    )
                };
                assert!(
                    !nav.foot_step_crosses(at, next),
                    "from {start:?}, step {step}: {at:?} -> {next:?} crosses a box"
                );
                at = next;
            }
            assert!(
                !nav.is_foot_wall_world(at.0, at.1),
                "from {start:?} the walk out ends inside a box at {at:?}"
            );
        }
    }
    assert!(
        inside > 400 && both > 20,
        "the samples missed the corner: {inside} inside, {both} in both boxes"
    );
}

/// The root of the Langres stall (seed 42): a squad fresh from its building has no goal
/// slots, and its men used to ride along with the centre through anything. A man carried
/// across a fence or box was put back by the wall backstop every tick, stayed there for the
/// rest of the match and held whatever point he stood on. A fresh squad whose flank walks
/// into a `movement_blocker` now keeps every man out of the box and brings all of them.
#[test]
fn a_fresh_squad_walking_past_a_solid_prop_leaves_no_man_behind() {
    let (map, _, _) = row_map("movement_blocker", 21.0, 1);
    let mut w = world_on(map);
    let id = squad(&mut w, 0, SquadRole::LineInfantry, 9.0, 6.6);
    let goal = (33.0, 6.6);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: id,
            x: goal.0,
            z: goal.1,
            facing: None,
        }],
    );
    {
        // As it leaves its building for the rally point: a way to walk and no goal slots.
        let sq = w.squads.get_mut(&id).unwrap();
        // A line across the way: the right flank (z 3.6 and 4.8) walks straight at the box.
        sq.slot_offsets = (0..sq.models)
            .map(|i| (0.0, -3.0 + i as f32 * 1.2))
            .collect();
        sq.slot_goal_offsets.clear();
        assert!(sq.models >= 4 && sq.target_pos.is_some());
    }
    let mut before = men(&w, id);
    let mut worst = 0.0f32;
    for tick in 0..(60 * SIM_TICK_HZ as usize) {
        w.step();
        let c = (w.squads[&id].x, w.squads[&id].z);
        let now = men(&w, id);
        for (m, was) in now.iter().zip(before.iter()) {
            assert!(
                w.nav.solid_at(m.0, m.1).is_none(),
                "tick {tick}: a soldier stands inside the blocker at {m:?}"
            );
            assert!(
                !w.nav.foot_step_crosses(*was, *m),
                "tick {tick}: a soldier stepped through the blocker, {was:?} -> {m:?}"
            );
            worst = worst.max(dist_sq(m.0, m.1, c.0, c.1).sqrt());
        }
        before = now;
    }
    let c = (w.squads[&id].x, w.squads[&id].z);
    assert!(
        dist_sq(c.0, c.1, goal.0, goal.1) <= 2.5 * 2.5,
        "the squad stands at {c:?}"
    );
    for m in men(&w, id) {
        let d = dist_sq(m.0, m.1, c.0, c.1).sqrt();
        assert!(d < 5.0, "a soldier was left {d:.1} m behind at {m:?}");
    }
    assert!(
        worst < 12.0,
        "a soldier fell {worst:.1} m behind on the way"
    );
}

/// Two men who stand inside a blocker anyway (one each side of its centre line) walk out
/// of it on their own side, never through it, and the man on the far side comes round the
/// end to his squad.
#[test]
fn soldiers_inside_a_solid_prop_walk_out_and_rejoin_without_crossing_it() {
    let (map, _, _) = row_map("movement_blocker", 21.0, 1);
    let mut w = world_on(map);
    let id = squad(&mut w, 0, SquadRole::LineInfantry, 16.0, 0.0);
    {
        let sq = w.squads.get_mut(&id).unwrap();
        let n = sq.models as usize;
        let mut slots: Vec<(f32, f32)> = (0..n)
            .map(|i| (-1.0 - (i / 2) as f32, if i % 2 == 0 { 0.8 } else { -0.8 }))
            .collect();
        sq.slot_goal_offsets = slots.clone();
        slots[0] = (4.5, 0.5); // (20.5, 0.5): inside, west of the centre line
        slots[1] = (5.5, -0.5); // (21.5, -0.5): inside, east of it
        sq.slot_offsets = slots;
    }
    let start = men(&w, id);
    assert!(
        w.nav.solid_at(start[0].0, start[0].1).is_some()
            && w.nav.solid_at(start[1].0, start[1].1).is_some()
    );
    let mut before = start;
    let mut east_seen = false;
    for tick in 0..(45 * SIM_TICK_HZ as usize) {
        w.step();
        let now = men(&w, id);
        for (m, was) in now.iter().zip(before.iter()) {
            assert!(
                !w.nav.foot_step_crosses(*was, *m),
                "tick {tick}: a soldier stepped through the blocker, {was:?} -> {m:?}"
            );
        }
        if tick == SIM_TICK_HZ as usize * 2 {
            for m in &now {
                assert!(
                    w.nav.solid_at(m.0, m.1).is_none(),
                    "after two seconds a soldier still stands inside the blocker at {m:?}"
                );
            }
        }
        east_seen |= now[1].0 > 22.3;
        before = now;
    }
    assert!(
        east_seen,
        "the man east of the centre line did not leave by the east face"
    );
    let c = (w.squads[&id].x, w.squads[&id].z);
    for m in men(&w, id) {
        let d = dist_sq(m.0, m.1, c.0, c.1).sqrt();
        assert!(
            d < 5.0,
            "a soldier is still {d:.1} m from his squad at {m:?}"
        );
        assert!(m.0 < 19.5, "a soldier stayed beyond the blocker at {m:?}");
    }
}

// =======================================================================================
// Map barbed wire: stops soldiers, gives way to a hull and to a blast
// =======================================================================================

/// Retail `barbed_wire_01` has `impass_ext/land` and no crush flag: it stops soldiers and
/// no vehicle. Seven pieces across the way (30.8 m) send a squad round the end and leave
/// every vehicle class a straight road.
#[test]
fn map_barbed_wire_stops_soldiers_and_no_vehicle() {
    let (map, _, half) = row_map("barbed_wire_01", 21.0, 7);
    assert!((half - 15.4).abs() < 0.01);
    let nav = NavGrid::from_map(&map);
    assert_eq!(nav.solids().len(), 7);
    assert!(
        nav.solids()
            .iter()
            .all(|s| s.tier == CrushTier::Light && s.hp == 50.0)
    );
    for agent in [NavAgent::Infantry, NavAgent::InfantryVaulting] {
        for z in [-14.0f32, -6.0, 0.0, 6.0, 14.0] {
            assert!(
                nav.is_blocked_world_for(21.0, z, agent),
                "{agent:?} stands in the wire at z {z}"
            );
        }
        let from = (11.0f32, 1.0f32);
        let path = nav.find_path_for(from.0, from.1, 31.0, 1.0, agent);
        assert!(!path.is_empty());
        assert!(
            route_len(from, &path) > 35.0,
            "{agent:?} went through the wire (no soldier hops it)"
        );
        assert_route_clear(&nav, from, &path, agent);
    }
    for agent in VEHICLES {
        for iz in -40..=40 {
            for ix in 0..=48 {
                let (x, z) = (9.0 + ix as f32 * 0.5, iz as f32 * 0.5);
                assert!(
                    !nav.is_blocked_world_for(x, z, agent),
                    "{agent:?} is stopped by wire at ({x}, {z})"
                );
            }
        }
        let from = (11.0f32, 1.0f32);
        let path = nav.find_path_for(from.0, from.1, 31.0, 1.0, agent);
        assert!(
            route_len(from, &path) < 21.0,
            "{agent:?} went round wire it drives through"
        );
    }
    // Wire is not solid ground: nothing but a soldier's feet is stopped.
    assert!(!nav.is_blocked_world(21.0, 1.0));
}

/// On the live sim: the squad walks round the wire and never through it; a scout car
/// (light crush) drives straight through, flattens the piece in its way, and the squad's
/// next walk goes through the gap the car left.
#[test]
fn a_hull_flattens_map_wire_and_opens_the_way_for_the_squad() {
    let (map, ids, half) = row_map("barbed_wire_01", 21.0, 7);
    let mut w = world_on(map);
    let rifles = squad(&mut w, 0, SquadRole::LineInfantry, 9.0, 0.0);
    let (_, strayed) = travel_checked(&mut w, rifles, (33.0, 0.0), 90 * SIM_TICK_HZ as usize);
    assert!(
        strayed > half - 1.0,
        "the squad did not go round the wire: strayed {strayed:.1} m"
    );
    assert_eq!(w.nav.solids().len(), 7, "soldiers do not flatten wire");

    let car = squad(&mut w, 0, SquadRole::ScoutVehicle, 9.0, 0.0);
    assert_eq!(
        w.squads[&car].crush_tier(),
        Some(CrushTier::Light),
        "the test needs a light crusher"
    );
    assert!(
        w.squads[&car].uses_wheeled_drive(),
        "the test needs a wheeled car: fences stay up under one, wire does not"
    );
    // Nose to the east, at the wire.
    w.squads.get_mut(&car).unwrap().facing_yaw = std::f32::consts::FRAC_PI_2;
    let (_, strayed) = travel_checked(&mut w, car, (33.0, 0.0), 60 * SIM_TICK_HZ as usize);
    assert!(
        strayed < 2.5,
        "the car swerved for wire it drives through: {strayed:.1} m"
    );
    assert_eq!(
        w.nav.solids().len(),
        6,
        "the car flattened the one piece in its way"
    );
    assert!(
        w.destroyed_props.contains(&ids[3]),
        "the renderer is told the middle piece is gone: {:?}",
        w.destroyed_props
    );
    assert_eq!(
        w.nav.foot_walls().len(),
        6,
        "the piece's box no longer holds soldiers out"
    );

    put(&mut w, rifles, 9.0, 0.0);
    let (_, strayed) = travel_checked(&mut w, rifles, (33.0, 0.0), 60 * SIM_TICK_HZ as usize);
    assert!(
        strayed < 3.0,
        "the squad still walks round the gap: strayed {strayed:.1} m"
    );
}

/// A blast wears a solid prop down by its retail hitpoints: `barbed_wire_01` (50) goes with
/// one 80-damage shell, `barbed_wire_trench` (300) with the fourth. A `movement_blocker`
/// and a grove (retail keeps it in the path map when dead) outlast shells and a demolition
/// charge.
#[test]
fn a_blast_removes_map_wire_by_its_retail_hitpoints_and_nothing_removes_a_blocker() {
    let mut map = gameplay_tests::test_map(false);
    let wire = add_prop(&mut map, "barbed_wire_01", 21.0, 0.0);
    let trench = add_prop(&mut map, "barbed_wire_trench", 21.0, 30.0);
    let blocker = add_prop(&mut map, "movement_blocker", 21.0, -30.0);
    let grove = add_prop(&mut map, "grove_l_02", 21.0, 60.0);
    let mut w = world_on(map);
    let standing = |w: &SimWorld| {
        w.nav
            .solids()
            .iter()
            .map(|s| s.entity_id)
            .collect::<Vec<u32>>()
    };
    assert_eq!(standing(&w), vec![wire, trench, blocker, grove]);

    // A shell that lands 10 m off touches nothing.
    w.terrain_blast(31.0, 0.0, 4.0, 80.0, TerrainBlastKind::Explosive, None);
    assert_eq!(standing(&w).len(), 4);
    w.terrain_blast(21.0, 0.0, 4.0, 80.0, TerrainBlastKind::Explosive, None);
    assert_eq!(
        standing(&w),
        vec![trench, blocker, grove],
        "one shell clears barbed_wire_01"
    );
    assert!(w.destroyed_props.contains(&wire));
    assert!(
        !w.nav.is_blocked_world_for(21.0, 0.0, NavAgent::Infantry),
        "the ground under the wire is open again"
    );

    for shell in 1..=3 {
        w.terrain_blast(21.0, 30.0, 4.0, 80.0, TerrainBlastKind::Explosive, None);
        assert!(
            standing(&w).contains(&trench),
            "shell {shell}: the trench wire has 300 hp"
        );
    }
    w.terrain_blast(21.0, 30.0, 4.0, 80.0, TerrainBlastKind::Explosive, None);
    assert_eq!(
        standing(&w),
        vec![blocker, grove],
        "the fourth shell clears the trench wire"
    );

    for (x, z) in [(21.0f32, -30.0f32), (21.0, 60.0)] {
        for _ in 0..20 {
            w.terrain_blast(x, z, 6.0, 400.0, TerrainBlastKind::Explosive, None);
        }
        w.terrain_blast(x, z, 6.0, 400.0, TerrainBlastKind::Demolition, None);
    }
    assert_eq!(
        standing(&w),
        vec![blocker, grove],
        "no blast removes a movement blocker or a grove"
    );
    for hull in [CrushTier::Light, CrushTier::Medium, CrushTier::Heavy] {
        assert!(
            w.crush_props_under(21.0, -30.0, hull).is_empty(),
            "{hull:?} crushed a movement blocker"
        );
        assert!(
            w.crush_props_under(22.0, 60.0, hull).is_empty(),
            "{hull:?} crushed a grove"
        );
    }
    assert_eq!(standing(&w), vec![blocker, grove]);
}

// =======================================================================================
// Crush tiers, footprints, what is left alone
// =======================================================================================

/// The `impass_ext` crush flags decide which hull is stopped: a lamp post stops soldiers
/// only, a campfire soldiers and light vehicles (a medium tank flattens it), a grove
/// everyone.
#[test]
fn the_crush_flags_decide_which_hull_a_solid_prop_stops() {
    let mut map = gameplay_tests::test_map(false);
    let lamp = add_prop(&mut map, "rural_lamp_soviet_01", 21.0, 1.0);
    let fire = add_prop(&mut map, "buildable_campfire_mp", 41.0, 1.0);
    let grove = add_prop(&mut map, "grove_l_02", 61.0, 1.0);
    let mut w = world_on(map);
    let at = |w: &SimWorld, id: u32| {
        let s = w
            .nav
            .solids()
            .iter()
            .find(|s| s.entity_id == id)
            .copied()
            .expect("standing");
        (s.x, s.z, s.tier)
    };
    let stopped =
        |w: &SimWorld, x: f32, z: f32| EVERYONE.map(|a| w.nav.is_blocked_world_for(x, z, a));
    let (lx, lz, lt) = at(&w, lamp);
    let (fx, fz, ft) = at(&w, fire);
    let (gx, gz, gt) = at(&w, grove);
    assert_eq!(
        (lt, ft, gt),
        (CrushTier::Light, CrushTier::Medium, CrushTier::Uncrushable)
    );
    //                                  foot  vault wheel light  medium heavy
    assert_eq!(
        stopped(&w, lx, lz),
        [true, true, false, false, false, false],
        "a lamp post"
    );
    assert_eq!(
        stopped(&w, fx, fz),
        [true, true, true, true, false, false],
        "a campfire"
    );
    assert_eq!(
        stopped(&w, gx, gz),
        [true, true, true, true, true, true],
        "a grove"
    );

    // A light hull cannot flatten the campfire; a medium tank can. The lamp goes under anything.
    assert!(w.crush_props_under(fx, fz, CrushTier::Light).is_empty());
    assert_eq!(w.crush_props_under(lx, lz, CrushTier::Light), vec![lamp]);
    assert_eq!(w.crush_props_under(fx, fz, CrushTier::Medium), vec![fire]);
    assert!(w.crush_props_under(gx, gz, CrushTier::Heavy).is_empty());
    assert_eq!(stopped(&w, lx, lz), [false; 6]);
    assert_eq!(stopped(&w, fx, fz), [false; 6]);
    assert_eq!(stopped(&w, gx, gz), [true; 6]);
    assert!(
        w.destroyed_props.contains(&lamp)
            && w.destroyed_props.contains(&fire)
            && !w.destroyed_props.contains(&grove)
    );
    // A hull that passes 3 m from a prop leaves it standing.
    w.nav.add_solid(crate::NavSolid {
        entity_id: 9001,
        x: 0.0,
        z: -40.0,
        tangent_x: 1.0,
        tangent_z: 0.0,
        half_len: 0.3,
        half_depth: 0.3,
        tier: CrushTier::Light,
        hp: 0.0,
    });
    assert!(w.crush_props_under(3.0, -40.0, CrushTier::Heavy).is_empty());
    assert_eq!(
        w.crush_props_under(1.5, -40.0, CrushTier::Light),
        vec![9001]
    );
}

/// Issue #133: vehicles drove through the pipes of the ports and nothing ever broke one. A
/// scout car goes round a `large_pipe`, a medium tank goes over it and flattens it, and
/// soldiers still walk round what is left.
#[test]
fn a_medium_tank_crushes_a_large_pipe_and_a_car_goes_round_it() {
    let (map, ids, half) = row_map("large_pipe", 21.0, 1);
    let mut w = world_on(map);
    let solid = w.nav.solids()[0];
    assert_eq!((solid.entity_id, solid.tier), (ids[0], CrushTier::Medium));
    assert_eq!(w.nav.foot_walls().len(), 1, "one box, not a wall piece and a solid prop");
    let car = squad(&mut w, 0, SquadRole::ScoutVehicle, 7.0, 0.0);
    w.squads.get_mut(&car).unwrap().facing_yaw = std::f32::consts::FRAC_PI_2;
    let (_, strayed) = travel_checked(&mut w, car, (35.0, 0.0), 60 * SIM_TICK_HZ as usize);
    assert!(strayed > half - 1.0, "the car drove through the pipe: strayed {strayed:.1} m");
    assert!(w.destroyed_props.is_empty());

    w.squads.remove(&car);
    let tank = squad(&mut w, 0, SquadRole::LightTank, 7.0, 0.0);
    assert_eq!(w.squads[&tank].crush_tier(), Some(CrushTier::Medium), "the test needs one");
    w.squads.get_mut(&tank).unwrap().facing_yaw = std::f32::consts::FRAC_PI_2;
    let (_, strayed) = travel_checked(&mut w, tank, (35.0, 0.0), 60 * SIM_TICK_HZ as usize);
    assert!(strayed < 3.0, "the tank went round: {strayed:.1} m");
    assert!(w.nav.solids().is_empty() && w.nav.foot_walls().is_empty());
    assert!(w.destroyed_props.contains(&ids[0]), "the renderer is told the pipe is gone");
}

/// A pipe has retail hitpoints: shells wear it down and the ground under it opens.
#[test]
fn a_blast_breaks_a_large_pipe() {
    let (map, ids, _) = row_map("large_pipe", 21.0, 1);
    let mut w = world_on(map);
    let hp = poz2_map::retail_solid_prop("large_pipe").unwrap().hp;
    assert!(hp > 0.0);
    w.terrain_blast(21.0, 0.0, 4.0, hp * 0.6, TerrainBlastKind::Explosive, None);
    assert_eq!(w.nav.solids().len(), 1, "damaged, and standing");
    w.terrain_blast(21.0, 0.0, 4.0, hp * 0.6, TerrainBlastKind::Explosive, None);
    assert!(w.nav.solids().is_empty());
    assert!(w.destroyed_props.contains(&ids[0]));
    assert!(!w.nav.is_blocked_world_for(21.0, 0.0, NavAgent::Infantry));
}

/// The box sits where retail stamps it: at the blueprint's simbox offset from the
/// placement, turned with the placement's heading, upright even when the prop is tilted.
#[test]
fn a_solid_prop_stands_at_its_simbox_offset_and_heading() {
    let prop = poz2_map::retail_solid_prop("grove_l_02").unwrap();
    assert!(
        prop.off_x.abs() > 3.0 && prop.off_z.abs() > 1.0,
        "the test needs an off-centre box: {prop:?}"
    );
    // Blueprint x along world +x, blueprint z along world +z; then the same turned a
    // quarter (x along +z, z along -x); then the first tipped 60 degrees about its x axis.
    let (c, s) = (60.0f32.to_radians().pcos(), 60.0f32.to_radians().psin());
    // (basis x, basis y, basis z, box centre off the placement, box heading)
    type Case = ([f32; 3], [f32; 3], [f32; 3], (f32, f32), (f32, f32));
    let cases: [Case; 3] = [
        (
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            (-prop.off_x, prop.off_z),
            (1.0, 0.0),
        ),
        (
            [0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0],
            [-1.0, 0.0, 0.0],
            (-prop.off_z, -prop.off_x),
            (0.0, 1.0),
        ),
        (
            [1.0, 0.0, 0.0],
            [0.0, c, s],
            [0.0, -s, c],
            (-prop.off_x, prop.off_z),
            (1.0, 0.0),
        ),
    ];
    for (basis_x, basis_y, basis_z, want_off, want_tangent) in cases {
        let mut map = gameplay_tests::test_map(false);
        map.placed_entities.push(PlacedEntity {
            id: 42,
            ebp_name: "ebps\\environment\\art_ambient\\objects\\vegetation\\grove_l_02".into(),
            basis_x,
            basis_y,
            basis_z,
            pos: [30.0, 0.0, -20.0],
        });
        let nav = NavGrid::from_map(&map);
        let solid = nav.solids()[0];
        assert!(
            (solid.x - 30.0 - want_off.0).abs() < 1e-3
                && (solid.z + 20.0 - want_off.1).abs() < 1e-3,
            "box centre {solid:?}, wanted offset {want_off:?}"
        );
        assert!(
            (solid.tangent_x - want_tangent.0).abs() < 1e-3
                && (solid.tangent_z - want_tangent.1).abs() < 1e-3,
            "heading {solid:?}"
        );
        assert!(
            (solid.half_len - prop.half_x).abs() < 1e-3
                && (solid.half_depth - prop.half_z).abs() < 1e-3,
            "a tilt does not shrink the box: {solid:?}"
        );
        // Inside the box near each corner, and just outside each side.
        for (a, d) in [(0.95f32, 0.9f32), (-0.95, 0.9), (0.95, -0.9), (-0.95, -0.9)] {
            let (along, across) = (a * solid.half_len, d * solid.half_depth);
            let (x, z) = (
                solid.x + solid.tangent_x * along - solid.tangent_z * across,
                solid.z + solid.tangent_z * along + solid.tangent_x * across,
            );
            assert!(
                nav.is_blocked_world_for(x, z, NavAgent::Infantry),
                "inside the box at ({x:.1}, {z:.1})"
            );
            let (along, across) = (a * (solid.half_len + 1.0), d * (solid.half_depth + 1.2));
            let (x, z) = (
                solid.x + solid.tangent_x * along - solid.tangent_z * across,
                solid.z + solid.tangent_z * along + solid.tangent_x * across,
            );
            assert!(
                !nav.is_blocked_world_for(x, z, NavAgent::Infantry),
                "outside the box at ({x:.1}, {z:.1})"
            );
        }
    }
}

/// Only the table's props are stamped: a capture point keeps its flag ring, a cover prop
/// its cover stamp, a prop off the playable area is skipped, and a retail wall piece stays
/// a wall piece.
#[test]
fn capture_points_cover_props_and_props_off_the_map_are_left_alone() {
    let mut map = gameplay_tests::test_map(false);
    for stem in [
        "territory_point_mp",
        "victory_point",
        "territory_fuel_point_mp",
        "territory_munitions_point_mp",
        "military_hospital",
        "support_bay",
    ] {
        assert!(
            poz2_map::retail_solid_prop(stem).is_none(),
            "{stem} is a capture point, not a solid prop"
        );
        add_prop(&mut map, stem, 20.0, 20.0);
    }
    add_prop(&mut map, "movement_blocker", 400.0, 0.0);
    add_prop(&mut map, "movement_blocker", 0.0, -300.0);
    let on_map = add_prop(&mut map, "movement_blocker", 126.0, 0.0);
    let nav = NavGrid::from_map(&map);
    assert_eq!(
        nav.solids().iter().map(|s| s.entity_id).collect::<Vec<_>>(),
        vec![on_map],
        "only the blocker that reaches the map"
    );
    assert!(!nav.is_blocked_world_for(20.0, 20.0, NavAgent::Infantry));
    // A blocker on the map's edge closes its cells on the map and none beyond.
    assert!(nav.is_blocked_world_for(126.0, 0.5, NavAgent::Tracked));
    // No wall piece men climb over is a solid prop, and no cover prop is one.
    for row in poz2_map::RETAIL_SOLID_PROPS {
        assert!(
            poz2_map::retail_wall_prop(row.0).is_none_or(|w| !w.vaultable),
            "{} is in both tables",
            row.0
        );
        assert!(
            poz2_map::classify_cover_prop(row.0, None).is_none(),
            "{} is a cover prop too",
            row.0
        );
    }
    // A cover prop placed under a solid stem's id keeps to the cover rule.
    let mut map = gameplay_tests::test_map(false);
    let id = add_prop(&mut map, "movement_blocker", 21.0, 1.0);
    map.cover.objects.push(poz2_map::CoverObject {
        entity_id: id,
        destructible: true,
        x: 21.0,
        z: 1.0,
        tangent_x: 0.0,
        tangent_z: 1.0,
        normal_x: -1.0,
        normal_z: 0.0,
        half_len: 1.0,
        half_depth: 0.3,
        level: 1,
        crush_tier: CrushTier::Light,
        hp: 10.0,
        max_hp: 10.0,
        blocks_infantry: false,
        ..Default::default()
    });
    assert!(NavGrid::from_map(&map).solids().is_empty());
}

/// A saved grid keeps its solid props, their hitpoints and what they close; a grid saved
/// before this milestone loads with none.
#[test]
fn a_saved_nav_grid_keeps_its_solid_props() {
    let (map, _, _) = row_map("barbed_wire_trench", 21.0, 3);
    let mut nav = NavGrid::from_map(&map);
    assert!(
        nav.blast_solids_near(21.0, 0.0, 2.0, 120.0, false)
            .is_empty(),
        "300 hp: one hit leaves it standing"
    );
    let json = serde_json::to_string(&nav).expect("serialize");
    let back: NavGrid = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back.solids(), nav.solids());
    assert!(back.solids().iter().any(|s| s.hp == 180.0));
    for iz in -20..=20 {
        for agent in EVERYONE {
            let z = iz as f32 * 0.5;
            assert_eq!(
                back.is_blocked_world_for(21.0, z, agent),
                nav.is_blocked_world_for(21.0, z, agent)
            );
        }
    }
    let mut old: serde_json::Value = serde_json::from_str(&json).unwrap();
    for key in ["solids", "solid_tier", "solid_core"] {
        assert!(
            old.as_object_mut().unwrap().remove(key).is_some(),
            "{key} is saved"
        );
    }
    let old: NavGrid =
        serde_json::from_value(old).expect("a grid saved before Milestone 64c still loads");
    assert!(old.solids().is_empty());
}

// =======================================================================================
// The installed game
// =======================================================================================

/// BUG-219 gate on the installed game: [`poz2_map::RETAIL_SOLID_PROPS`] is exactly what
/// [`crate::movement::solid_props::retail_solid_verdict`] reads from `AttribArchive.sga`: every environment
/// and gameplay blueprint with `impass_ext/land` that is not a wall piece with cover, a house,
/// a capture point, a bridge or a cover prop, with its simbox, offset, crush tier,
/// hitpoints and line-of-sight flags.
#[test]
fn live_m64c_solid_table_matches_the_archive() {
    use crate::movement::solid_props::{
        in_solid_table_scope, retail_solid_verdict, SolidSkip, SolidVerdict,
    };
    use poz2_rgd::RgdFile;
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let folders = poz2_map::EbpFolderIndex::build(&lv.vfs);
    let mut seen = std::collections::BTreeSet::new();
    let mut skipped: std::collections::BTreeMap<SolidSkip, usize> =
        std::collections::BTreeMap::new();
    let mut others = std::collections::BTreeSet::new();
    for e in lv.vfs.iter() {
        let p = e.vfs_path.as_str();
        if !in_solid_table_scope(p) {
            continue;
        }
        let Some(rgd) = lv.vfs.read(p).ok().and_then(|b| RgdFile::parse(&b).ok()) else {
            continue;
        };
        let stem = poz2_map::walls::prop_stem(p);
        let facts = match retail_solid_verdict(&stem, &rgd.root, folders.folder_of(&stem)) {
            None => {
                others.insert(stem);
                continue;
            }
            Some(SolidVerdict::OddFlags(flags)) => {
                panic!("{p}: impass_ext crush flags off the ladder: {flags:?}")
            }
            Some(SolidVerdict::Covered(skip)) => {
                *skipped.entry(skip).or_default() += 1;
                others.insert(stem);
                continue;
            }
            Some(SolidVerdict::Row(facts)) => facts,
        };
        let row = poz2_map::retail_solid_prop(p).unwrap_or_else(|| {
            panic!(
                "{p} is missing from RETAIL_SOLID_PROPS: {}",
                crate::movement::solid_props::solid_row_source(&stem, &facts)
            )
        });
        for (got, want, what) in [
            (row.half_x, facts.half_x, "simbox scale x"),
            (row.half_z, facts.half_z, "simbox scale z"),
            (row.off_x, facts.off_x, "simbox offset x"),
            (row.off_z, facts.off_z, "simbox offset z"),
            (row.half_height, facts.half_height, "simbox scale y"),
            (row.hp, facts.hp, "hitpoints"),
        ] {
            assert!(
                (got - want).abs() < 1e-3,
                "{p}: {what} {got} vs retail {want}"
            );
        }
        assert_eq!(row.tier, facts.tier, "{p}: crush tier");
        assert_eq!(
            (row.shot_blocking, row.sight_blocking),
            (facts.shot_blocking, facts.sight_blocking),
            "{p}: line of sight"
        );
        seen.insert(row.stem.to_string());
    }
    assert_eq!(
        seen.len(),
        poz2_map::RETAIL_SOLID_PROPS.len(),
        "rows retail no longer has"
    );
    assert_eq!(seen.len(), 237);
    // Maps name a prop by its file stem: no other blueprint may share a solid prop's.
    let shared: Vec<&String> = seen.intersection(&others).collect();
    assert!(
        shared.is_empty(),
        "stems that are a solid prop in one folder and not in another: {shared:?}"
    );
    assert_eq!(
        skipped.get(&SolidSkip::NoBox),
        Some(&1),
        "building_facade_01_death alone has an empty simbox"
    );
    assert_eq!(
        skipped.get(&SolidSkip::Point),
        Some(&29),
        "capture points and objective buildings"
    );
    // The three blockers on the installed game: one impass_ext, three line-of-sight rules.
    let tiers = |t: CrushTier| {
        poz2_map::RETAIL_SOLID_PROPS
            .iter()
            .filter(|r| r.6 == t)
            .count()
    };
    assert_eq!(
        (
            tiers(CrushTier::Light),
            tiers(CrushTier::Medium),
            tiers(CrushTier::Heavy),
            tiers(CrushTier::Uncrushable)
        ),
        (40, 47, 1, 149)
    );
}

/// Issue #133: every blueprint with `wall_ext` that closes the ground is cover, can be climbed
/// or stands as a solid prop. The pipes and containers were none of these.
#[test]
fn live_every_wall_prop_is_cover_or_solid() {
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let folders = poz2_map::EbpFolderIndex::build(&lv.vfs);
    let mut solid = 0;
    for e in lv.vfs.iter() {
        let p = e.vfs_path.as_str();
        if !crate::movement::solid_props::in_solid_table_scope(p) {
            continue;
        }
        let Some(rgd) = lv.vfs.read(p).ok().and_then(|b| poz2_rgd::RgdFile::parse(&b).ok()) else {
            continue;
        };
        let closes = rgd.root.get_path(&["impass_ext", "land"]).and_then(poz2_rgd::RgdValue::as_bool);
        if rgd.root.get("wall_ext").is_none() || closes != Some(true) {
            continue;
        }
        let stem = poz2_map::walls::prop_stem(p);
        let is_cover = poz2_map::classify_cover_prop(&stem, folders.folder_of(&stem)).is_some();
        let is_solid = poz2_map::standing_solid_prop(&stem).is_some();
        solid += usize::from(is_solid && !is_cover);
        assert!(
            is_cover
                || is_solid
                || rgd.root.get("vaultable_ext").is_some()
                || rgd.root.get_path(&["hold_ext", "num_slots"]).is_some(),
            "{p}: vehicles drive through it"
        );
    }
    assert!(solid > 30, "{solid}");
}

/// The pipes of the port as reported in issue #133: each stands on the grid, stops a car and
/// falls to a medium tank.
#[test]
fn live_hamburg_pipes_stop_cars_and_fall_to_tanks() {
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    for name in ["6p_port_of_hamburg", "8p_port_of_hamburg"] {
        let Ok(map) = ScenarioMap::load_from_vfs(&lv.vfs, &format!("{name}.sgb")) else {
            continue;
        };
        let (hw, hh) = (map.info.playable_width * 0.5, map.info.playable_height * 0.5);
        let nav = NavGrid::from_map(&map);
        let pipes: Vec<&PlacedEntity> = map
            .placed_entities
            .iter()
            .filter(|e| poz2_map::walls::prop_stem(&e.ebp_name) == "large_pipe")
            .filter(|e| e.pos[0].abs() < hw && e.pos[2].abs() < hh)
            .collect();
        assert!(pipes.len() > 10, "{name}: {} pipes", pipes.len());
        for pipe in pipes {
            let solid = nav.solids().iter().find(|s| s.entity_id == pipe.id).copied();
            let solid = solid.unwrap_or_else(|| panic!("{name}: the pipe at {:?} is thin air", pipe.pos));
            assert_eq!(solid.tier, CrushTier::Medium);
            assert!(nav.is_blocked_world_for(solid.x, solid.z, NavAgent::Wheeled), "{name}: {solid:?}");
            // On a copy: the pipes lie end to end, and a hull takes its neighbours too.
            let mut rolled = nav.clone();
            assert!(!rolled.crush_solids_near(solid.x, solid.z, CrushTier::Light).contains(&pipe.id));
            assert!(rolled.crush_solids_near(solid.x, solid.z, CrushTier::Medium).contains(&pipe.id));
        }
    }
}

/// The ranked pool as `(scenario path, file stem)`.
pub(crate) fn ranked_pool(vfs: &poz2_vfs::Vfs) -> Vec<(String, String)> {
    poz2_map::scan_official_mp_maps(vfs, None)
        .into_iter()
        .filter(|m| m.is_automatch())
        .map(|m| {
            let stem = m
                .scenario_path
                .rsplit('/')
                .next()
                .unwrap_or("")
                .trim_end_matches(".sgb")
                .to_string();
            (m.scenario_path, stem)
        })
        .collect()
}

/// Three props that stand on cells the map's own compiled grid closes to fewer hulls than the
/// blueprint the game ships today, as `(map, stem)`. Thirteen of the fourteen cells still stop
/// soldiers and light hulls and lie among lighter props (hangar door sections, a brick wall,
/// concrete slabs); the last is the one cell of a small wired block, open in the grid. The sim
/// goes by the blueprint.
const LIGHTER_IN_THE_COMPILED_GRID: [(&str, &str); 3] = [
    ("6p_angermuende", "concrete_wired_01"),
    ("8p_west_wall", "hangar_frame_01"),
    ("highwaybaku", "fuel_container_l_01"),
];

/// BUG-219 gate on all ranked maps: every solid prop the nav grid stands up closes only
/// ground retail closes. The game's own compiled passability grid (`WLDI/IMPS`, first
/// block) has every 1 m cell whose centre lies in one of the sim's boxes closed to
/// soldiers, and closed to every vehicle class the prop's tier stops. Also pins the count:
/// 9,249 props of 157 blueprints, 1,288 of them plain and shot-only `movement_blocker` boxes.
/// Fourteen cells of three props ([`LIGHTER_IN_THE_COMPILED_GRID`]) are laxer.
#[test]
fn live_m64c_every_solid_prop_closes_ground_retail_closes_on_all_ranked_maps() {
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let pool = ranked_pool(&lv.vfs);
    assert_eq!(pool.len(), poz2_map::RETAIL_AUTOMATCH_LINEUP.len());
    let mut by_stem: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    let (mut cells, mut pieces, mut clumps, mut lighter) = (0usize, 0usize, 0usize, 0usize);
    for (path, stem) in &pool {
        let map = ScenarioMap::load_from_vfs(&lv.vfs, path).expect("load map");
        let (retail, _) = poz2_map::load_compiled_impass(&lv.vfs, &map)
            .unwrap_or_else(|| panic!("{stem}: no compiled grid"));
        let (pw, ph) = (map.info.playable_width, map.info.playable_height);
        let nav = NavGrid::from_map(&map);
        let names: std::collections::BTreeMap<u32, &str> = map
            .placed_entities
            .iter()
            .map(|e| (e.id, e.ebp_name.as_str()))
            .collect();
        for s in nav.solids() {
            let name = poz2_map::walls::prop_stem(names[&s.entity_id]);
            // Milestone 80 (BUG-460): the tree clumps counted as cover stand here too.
            if poz2_map::retail_solid_prop(&name).is_some() {
                pieces += 1;
                *by_stem.entry(name.clone()).or_default() += 1;
            } else if poz2_map::large_cover_prop(&name).is_none() {
                clumps += 1;
            }
            let reach = (s.half_len * s.half_len + s.half_depth * s.half_depth)
                .sqrt()
                .ceil() as i32
                + 1;
            let (bx, bz) = (s.x.floor() + 0.5, s.z.floor() + 0.5);
            for dz in -reach..=reach {
                for dx in -reach..=reach {
                    let (x, z) = (bx + dx as f32, bz + dz as f32);
                    if !s.contains(x, z, 0.0) {
                        continue;
                    }
                    let Some(cell) = retail.cell_world(x, z, pw, ph) else {
                        continue;
                    };
                    cells += 1;
                    let closed = poz2_map::compiled_cell_blocks(cell);
                    if closed < Some(s.tier)
                        && LIGHTER_IN_THE_COMPILED_GRID.contains(&(stem.as_str(), name.as_str()))
                    {
                        lighter += 1;
                        continue;
                    }
                    assert!(
                        closed >= Some(s.tier),
                        "{stem}: {name} {} closes ({x}, {z}) for {:?}, retail has {cell:#04x} there",
                        s.entity_id,
                        s.tier
                    );
                }
            }
        }
    }
    assert!(cells > 150_000, "retail cells checked: {cells}");
    assert_eq!(
        lighter, 14,
        "cells of the three named props the maps close to fewer hulls"
    );
    let wire: usize = [
        "barbed_wire_01",
        "barbed_wire_02",
        "barbed_wire_trench",
        "barbed_wire_trench_02",
    ]
    .iter()
    .map(|k| by_stem[*k])
    .sum();
    // Pieces, dense tree clumps, blueprints, plain blockers, shot blockers, wire. (The third
    // kind, `movement_blocker_sight_shot_block`, is not counted out: a Steam Workshop copy of
    // Crossing in the Woods, which the CLI's mod overlay mounts over the retail file when
    // subscribed, has one more.)
    let blockers = (by_stem["movement_blocker"], by_stem["movement_blocker_shot_block_only"]);
    assert_eq!(
        (pieces, clumps, by_stem.len(), blockers, wire),
        (9249, 3274, 157, (782, 506), 1019),
        "what stands on the ranked maps"
    );
}

/// Hill 400 (6 players), the map with the most `movement_blocker` boxes (219 plain, 223
/// shot blockers, 2 sight-and-shot blockers): every box is closed to soldiers and to wheeled, light, medium and heavy
/// vehicles, and every player still walks and drives to every other player's HQ and to
/// every capture point.
#[test]
fn live_hill_400_blockers_stop_everyone_and_seal_no_lane() {
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let Some((path, _)) = ranked_pool(&lv.vfs)
        .into_iter()
        .find(|(_, stem)| stem == "6p_hill_400")
    else {
        panic!("6p_hill_400 is not in the ranked pool");
    };
    let map = ScenarioMap::load_from_vfs(&lv.vfs, &path).expect("load map");
    let names: std::collections::BTreeMap<u32, String> = map
        .placed_entities
        .iter()
        .map(|e| (e.id, poz2_map::walls::prop_stem(&e.ebp_name)))
        .collect();
    let players: Vec<(PlayerId, Faction)> = (0..6)
        .map(|i| {
            (
                i as PlayerId,
                if i % 2 == 0 {
                    Faction::Soviet
                } else {
                    Faction::Wehrmacht
                },
            )
        })
        .collect();
    let w = SimWorld::from_map_with_setup(map, lv.db.clone(), &MatchSetup { seed: 64, players });
    let blockers: Vec<crate::NavSolid> = w
        .nav
        .solids()
        .iter()
        .filter(|s| names[&s.entity_id].starts_with("movement_blocker"))
        .copied()
        .collect();
    assert_eq!(
        blockers.len(),
        219 + 223 + 2,
        "plain, shot-only and sight-and-shot blockers"
    );
    for s in &blockers {
        assert_eq!(s.tier, CrushTier::Uncrushable);
        for agent in EVERYONE {
            assert!(
                w.nav.is_blocked_world_for(s.x, s.z, agent),
                "{agent:?} stands in blocker {} at ({:.0}, {:.0})",
                s.entity_id,
                s.x,
                s.z
            );
        }
    }
    let hqs: Vec<(f32, f32)> = w.players.iter().map(|p| (p.hq_x, p.hq_z)).collect();
    let goals: Vec<(f32, f32)> = hqs
        .iter()
        .copied()
        .chain(w.points.iter().map(|p| (p.x, p.z)))
        .collect();
    assert!(
        goals.len() > 20,
        "Hill 400's HQs and points: {}",
        goals.len()
    );
    for agent in [
        NavAgent::Infantry,
        NavAgent::Wheeled,
        NavAgent::Tracked,
        NavAgent::HeavyTracked,
    ] {
        let reach = w.nav.reach_from_for(hqs[0].0 + 12.0, hqs[0].1, agent);
        for &(x, z) in &goals {
            let near = (-5..=5)
                .flat_map(|dz| (-5..=5).map(move |dx| (x + dx as f32 * 2.0, z + dz as f32 * 2.0)))
                .any(|(px, pz)| reach.contains(px, pz));
            assert!(
                near,
                "{agent:?} from player 0's base cannot get within 10 m of ({x:.0}, {z:.0})"
            );
        }
    }
}

// =======================================================================================
// Capture credit (BUG-221)
// =======================================================================================

/// Two allies who take a point together both get the capture; the ally who is elsewhere
/// and the other team get nothing. The capture used to go to the lowest squad id alone,
/// so the last seat of a team that always walks with its allies read 0 captures.
#[test]
fn every_player_whose_squad_took_the_point_is_credited_with_the_capture() {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 6421,
            players: vec![
                (0, Faction::Soviet),
                (0, Faction::UsForces),
                (0, Faction::British),
                (1, Faction::Wehrmacht),
            ],
        },
    );
    w.squads.clear();
    w.points.clear();
    w.points.push(CapturePoint {
        id: 1,
        kind: PointKind::Strategic,
        x: 0.0,
        z: 0.0,
        sector_id: 0,
        owner_team: None,
        capture_progress: 0.0,
        capturing_team: None,
        contested: false,
    });
    let first = squad(&mut w, 0, SquadRole::LineInfantry, -3.0, 0.0);
    let second = squad(&mut w, 1, SquadRole::LineInfantry, 3.0, 0.0);
    let away = squad(&mut w, 2, SquadRole::LineInfantry, 60.0, 0.0);
    let enemy = squad(&mut w, 3, SquadRole::LineInfantry, -90.0, 60.0);
    assert!(
        first < second,
        "the old rule credited the lower squad id only"
    );
    for id in [first, second, away, enemy] {
        w.squads.get_mut(&id).unwrap().hold_fire = true;
    }
    for _ in 0..(40 * SIM_TICK_HZ as usize) {
        w.step();
        if w.points[0].owner_team == Some(0) {
            break;
        }
    }
    assert_eq!(w.points[0].owner_team, Some(0), "the point was not taken");
    let caps: Vec<u32> = w.match_stats.players.iter().map(|p| p.captures).collect();
    assert_eq!(caps, vec![1, 1, 0, 0], "captures per player");
}
