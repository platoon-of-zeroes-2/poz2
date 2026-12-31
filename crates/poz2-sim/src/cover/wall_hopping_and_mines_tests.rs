//! Milestone 60, Lane A gates (BUG-165, 166, 168, 169, 170, 173, 174, 175, 177, 178).
use poz2_map::portable_math::PortableMath;
use crate::*;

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

// =======================================================================================
// BUG-165: fences and walls stop infantry. BUG-178: a gate post is a post.
// =======================================================================================

use poz2_map::{CoverObject, PlacedEntity, ScenarioMap};

/// Add one retail wall piece along z at `(x, z)`: the placed entity and its cover prop.
fn add_piece(map: &mut ScenarioMap, stem: &str, x: f32, z: f32) {
    let id = 9000 + map.placed_entities.len() as u32;
    map.placed_entities.push(PlacedEntity {
        id,
        ebp_name: stem.into(),
        basis_x: [0.0, 0.0, 1.0],
        basis_y: [0.0, 1.0, 0.0],
        basis_z: [-1.0, 0.0, 0.0],
        pos: [x, 0.0, z],
    });
    let class = poz2_map::classify_cover_prop(stem, None).expect("a cover prop");
    let (crush_tier, max_hp) = poz2_map::crush_profile_for_prop(stem, None);
    map.cover.objects.push(CoverObject {
        entity_id: id,
        destructible: class.destructible,
        x,
        z,
        tangent_x: 0.0,
        tangent_z: 1.0,
        normal_x: -1.0,
        normal_z: 0.0,
        half_len: class.half_len,
        half_depth: class.half_depth,
        level: class.level,
        crush_tier,
        hp: max_hp,
        max_hp,
        blocks_infantry: false,
        directional: class.directional,
        shoot_through: class.shoot_through,
        halo_m: class.radius_m - class.half_len.min(class.half_depth),
    });
}

/// A test map with a straight wall of `pieces` `stem` pieces along z at `x`, centred on
/// z = 0. Returns the map and the wall's half length.
pub(crate) fn wall_map(stem: &str, x: f32, pieces: usize) -> (ScenarioMap, f32) {
    let prop = poz2_map::retail_wall_prop(stem).expect("a retail wall piece");
    let mut map = gameplay_tests::test_map(false);
    let step = prop.half_len * 2.0;
    for i in 0..pieces {
        add_piece(
            &mut map,
            stem,
            x,
            (i as f32 - (pieces as f32 - 1.0) * 0.5) * step,
        );
    }
    (map, step * pieces as f32 * 0.5)
}

pub(crate) fn world_on(map: ScenarioMap, f0: Faction, f1: Faction) -> SimWorld {
    SimWorld::from_map_with_setup(
        map,
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 6001,
            players: vec![(0, f0), (1, f1)],
        },
    )
}

pub(crate) fn men(w: &SimWorld, id: SquadId) -> Vec<(f32, f32)> {
    let sq = &w.squads[&id];
    sq.slot_offsets
        .iter()
        .take(sq.models as usize)
        .map(|o| (sq.x + o.0, sq.z + o.1))
        .collect()
}

/// What a checked walk saw.
#[derive(Debug, Default)]
struct Walk {
    /// Ticks until the squad stood still within `near` of the goal (`None`: never).
    arrived: Option<usize>,
    vaulted: bool,
    /// Farthest the squad's centre strayed from z = 0.
    max_abs_z: f32,
}

/// Order `id` to `goal` and step up to `ticks`. Panics the moment the squad's centre or any
/// of its men steps through a wall piece: any piece, or with `hops` only one without
/// retail `vaultable_ext`.
fn walk_checked(w: &mut SimWorld, id: SquadId, goal: (f32, f32), ticks: usize, hops: bool) -> Walk {
    walk_checked_near(w, id, goal, ticks, hops, 2.0)
}

/// [`walk_checked`] with its own arrival distance (a capture point's flag is an obstacle,
/// so a walk ordered onto it ends beside it).
fn walk_checked_near(
    w: &mut SimWorld,
    id: SquadId,
    goal: (f32, f32),
    ticks: usize,
    hops: bool,
    near: f32,
) -> Walk {
    let owner = w.squads[&id].owner;
    w.apply_commands(
        owner,
        &[SimCommand::Move {
            squad_id: id,
            x: goal.0,
            z: goal.1,
            facing: None,
        }],
    );
    let mut out = Walk::default();
    let mut prev_c = (w.squads[&id].x, w.squads[&id].z);
    let mut prev_men = men(w, id);
    for tick in 0..ticks {
        w.step();
        let c = (w.squads[&id].x, w.squads[&id].z);
        out.vaulted |= w.is_vaulting(id);
        out.max_abs_z = out.max_abs_z.max(c.1.abs());
        assert!(
            !w.nav.foot_step_crosses_for(prev_c, c, hops),
            "tick {tick}: the squad stepped through a wall, {prev_c:?} -> {c:?}"
        );
        let now = men(w, id);
        for (a, b) in prev_men.iter().zip(now.iter()) {
            assert!(
                !w.nav.foot_step_crosses_for(*a, *b, hops),
                "tick {tick}: a soldier stepped through a wall, {a:?} -> {b:?}"
            );
        }
        prev_c = c;
        prev_men = now;
        if out.arrived.is_none()
            && dist_sq(c.0, c.1, goal.0, goal.1) <= near * near
            && w.squads[&id].target_pos.is_none()
        {
            out.arrived = Some(tick);
        }
        if out
            .arrived
            .is_some_and(|t| tick >= t + 3 * SIM_TICK_HZ as usize)
        {
            break;
        }
    }
    out
}

/// BUG-165: a tall fence (retail `fence_tall_01`: `wall_ext`, `impass_ext/land`, no
/// `vaultable_ext`) stops every soldier. The squad walks round its end, Auto-Vault or not,
/// and nobody ends up on the wrong side on the way.
#[test]
fn infantry_walk_round_a_tall_fence_never_through_it() {
    // Barbed wire on farm fence posts too, which retail lets them vault.
    for (auto_vault, stem) in [false, true]
        .into_iter()
        .flat_map(|v| [(v, "fence_tall_01"), (v, "barbedwire_fence_l_01"), (v, "barbedwire_fence_s_01")])
    {
        let (map, half) = wall_map(stem, 10.0, 9);
        let mut w = world_on(map, Faction::Soviet, Faction::Wehrmacht);
        assert_eq!(w.nav.foot_walls().len(), 9);
        assert!(w.nav.foot_walls().iter().all(|p| !p.vaultable));
        if auto_vault {
            w.apply_commands(0, &[SimCommand::SetAutoVault { enabled: true }]);
        }
        let id = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
        let walk = walk_checked(
            &mut w,
            id,
            (20.0, 0.0),
            60 * SIM_TICK_HZ as usize,
            auto_vault,
        );
        assert!(
            walk.arrived.is_some(),
            "auto-vault {auto_vault}: never arrived, squad at ({}, {})",
            w.squads[&id].x,
            w.squads[&id].z
        );
        assert!(
            !walk.vaulted,
            "auto-vault {auto_vault}: hopped a fence retail gives no vault"
        );
        assert!(
            walk.max_abs_z > half,
            "auto-vault {auto_vault}: went {} m wide of a {half} m half wall",
            walk.max_abs_z
        );
        assert!(
            men(&w, id).iter().all(|m| m.0 > 10.3),
            "every man stands past the fence: {:?}",
            men(&w, id)
        );
    }
}

/// BUG-165: a low stone wall (retail `rough_m_01` carries `vaultable_ext`) still stops a
/// squad whose owner left Auto-Vault off (the default): it walks round. With Auto-Vault on
/// the squad plans across, hops it and is there sooner.
#[test]
fn auto_vault_off_walks_round_a_low_wall_and_on_hops_it() {
    let run = |auto_vault: bool| {
        let (map, half) = wall_map("rough_m_01", 10.0, 9);
        let mut w = world_on(map, Faction::Soviet, Faction::Wehrmacht);
        assert!(w.nav.foot_walls().iter().all(|p| p.vaultable));
        assert!(!w.auto_vault(0), "Auto-Vault is off by default");
        if auto_vault {
            w.apply_commands(0, &[SimCommand::SetAutoVault { enabled: true }]);
        }
        let id = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
        w.step();
        assert_eq!(w.squad_hops_walls(id), auto_vault);
        let walk = walk_checked(
            &mut w,
            id,
            (20.0, 0.0),
            60 * SIM_TICK_HZ as usize,
            auto_vault,
        );
        assert!(
            walk.arrived.is_some(),
            "auto-vault {auto_vault}: never arrived"
        );
        assert!(
            men(&w, id).iter().all(|m| m.0 > 10.6),
            "auto-vault {auto_vault}: every man is past the wall: {:?}",
            men(&w, id)
        );
        (walk, half)
    };
    let (off, half) = run(false);
    assert!(
        !off.vaulted && off.max_abs_z > half,
        "off: walked round ({off:?})"
    );
    let (on, _) = run(true);
    assert!(on.vaulted && on.max_abs_z < 3.0, "on: hopped it ({on:?})");
    assert!(
        on.arrived < off.arrived,
        "the hop is the short way: {on:?} vs {off:?}"
    );
}

/// BUG-165: a formation ordered right beside a fence keeps every man on the squad's side
/// of it. The slots that would fall past the fence are pulled back to it.
#[test]
fn formation_slots_stay_on_the_squad_side_of_a_fence() {
    for stem in ["fence_tall_01", "rough_m_01"] {
        let (map, _) = wall_map(stem, 10.0, 9);
        let mut w = world_on(map, Faction::Soviet, Faction::Wehrmacht);
        let id = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
        // Facing north: the line runs east-west, so its east end reaches past x = 10.
        w.apply_commands(
            0,
            &[SimCommand::Move {
                squad_id: id,
                x: 8.4,
                z: 0.0,
                facing: Some(0.0),
            }],
        );
        let mut prev = men(&w, id);
        for tick in 0..(20 * SIM_TICK_HZ as usize) {
            w.step();
            let now = men(&w, id);
            for (a, b) in prev.iter().zip(now.iter()) {
                assert!(
                    !w.nav.foot_step_crosses(*a, *b),
                    "{stem} tick {tick}: a soldier stepped through, {a:?} -> {b:?}"
                );
            }
            prev = now;
        }
        assert!(
            w.squads[&id].target_pos.is_none(),
            "{stem}: the squad arrived"
        );
        assert!(
            men(&w, id).iter().all(|m| m.0 < 10.0),
            "{stem}: a man stands past the fence: {:?}",
            men(&w, id)
        );
        assert!(
            men(&w, id)
                .iter()
                .all(|m| !w.nav.is_foot_wall_world(m.0, m.1)),
            "{stem}: a man stands in the fence: {:?}",
            men(&w, id)
        );
    }
}

/// BUG-165: the explicit vault order takes a squad over a retail-vaultable wall and is
/// refused at one without `vaultable_ext`.
#[test]
fn ordered_vault_needs_a_retail_vaultable_wall() {
    for (stem, vaults) in [("rough_m_01", true), ("fence_tall_01", false)] {
        let (map, _) = wall_map(stem, 10.0, 9);
        let mut w = world_on(map, Faction::Soviet, Faction::Wehrmacht);
        let id = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
        assert!(
            walk_checked(&mut w, id, (8.0, 0.0), 20 * SIM_TICK_HZ as usize, false)
                .arrived
                .is_some()
        );
        w.apply_commands(
            0,
            &[SimCommand::VaultCover {
                squad_id: id,
                x: 12.5,
                z: 0.0,
            }],
        );
        assert_eq!(w.is_vaulting(id), vaults, "{stem}");
        for _ in 0..(6 * SIM_TICK_HZ) {
            w.step();
        }
        let past = men(&w, id).iter().filter(|m| m.0 > 10.0).count();
        if vaults {
            assert_eq!(
                past,
                w.squads[&id].models as usize,
                "{stem}: the whole squad followed over: {:?}",
                men(&w, id)
            );
        } else {
            assert_eq!(past, 0, "{stem}: nobody crossed: {:?}", men(&w, id));
        }
    }
}

/// BUG-165: blasting or crushing a fence opens it for infantry too.
#[test]
fn a_broken_fence_lets_infantry_through() {
    let (map, _) = wall_map("fence_tall_01", 10.0, 9);
    let mut w = world_on(map, Faction::Soviet, Faction::Wehrmacht);
    assert!(w.nav.foot_step_crosses((9.0, 0.0), (11.0, 0.0)));
    let straight = w.nav.find_path_for(0.0, 0.0, 20.0, 0.0, NavAgent::Infantry);
    assert!(straight.len() > 1, "round the fence: {straight:?}");
    // The centre piece goes (a tank drove through it).
    let gone: Vec<u32> = w
        .map
        .cover
        .objects
        .iter()
        .filter(|o| o.z.abs() < 0.1)
        .map(|o| o.entity_id)
        .collect();
    assert_eq!(gone.len(), 1);
    w.map_mut()
        .cover
        .objects
        .retain(|o| !gone.contains(&o.entity_id));
    let objects = w.map.cover.objects.clone();
    w.nav.restamp_cover_near(&objects, 10.0, 0.0, 6.0);
    assert_eq!(w.nav.foot_walls().len(), 8);
    assert!(!w.nav.foot_step_crosses((9.0, 0.0), (11.0, 0.0)));
    assert_eq!(
        w.nav.find_path_for(0.0, 0.0, 20.0, 0.0, NavAgent::Infantry),
        vec![(20.0, 0.0)]
    );
}

/// A stone wall along z at x = 10 with a road gate: two `rough_m_gate_post_01` posts
/// `gap` metres apart (face to face) and `rough_m_01` wall running off both of them.
fn gated_wall_map(gap: f32) -> ScenarioMap {
    let post = poz2_map::retail_wall_prop("rough_m_gate_post_01").unwrap();
    let wall = poz2_map::retail_wall_prop("rough_m_01").unwrap();
    let mut map = gameplay_tests::test_map(false);
    for side in [-1.0f32, 1.0] {
        let post_z = gap * 0.5 + post.half_len;
        add_piece(&mut map, "rough_m_gate_post_01", 10.0, side * post_z);
        for i in 0..8 {
            add_piece(
                &mut map,
                "rough_m_01",
                10.0,
                side * (post_z + post.half_len + wall.half_len * (2 * i + 1) as f32),
            );
        }
    }
    map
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

/// BUG-178: the root cause, away from Langres. A T-70 (retail light crush) cannot crush a
/// `rough_m_01` stone wall, so it needs the road gate. Every `rough_m*` piece used to get
/// the same 2.8 m half length, gate posts included, and two posts 7.5 m apart (Langres'
/// west gate) closed the gate on the 2 m grid. A post is 0.70 m now (its retail simbox).
#[test]
fn a_t70_drives_through_a_road_gate_in_a_stone_wall() {
    let post = poz2_map::classify_cover_prop("rough_m_gate_post_01", None).unwrap();
    assert!(
        (post.half_len - 0.7).abs() < 1e-3 && (post.half_depth - 0.681).abs() < 1e-3,
        "{post:?}"
    );
    let wall = poz2_map::classify_cover_prop("rough_m_01", None).unwrap();
    assert!(
        (wall.half_len - 2.007).abs() < 1e-3 && (wall.half_depth - 0.613).abs() < 1e-3,
        "{wall:?}"
    );
    for gap in [7.5f32, 10.6] {
        let mut w = world_on(gated_wall_map(gap), Faction::Soviet, Faction::Wehrmacht);
        let t70 = w
            .spawn_blueprint(0, variant_blueprint(&w.stats, UnitVariant::T70))
            .unwrap();
        put(&mut w, t70, -10.0, 0.0);
        let agent = w.squads[&t70].nav_agent();
        assert_eq!(agent, NavAgent::LightTracked);
        assert!(
            w.nav.is_blocked_world_for(10.0, 12.0, agent),
            "the wall stops a T-70"
        );
        let path = w.nav.find_path_for(-10.0, 0.0, 30.0, 0.0, agent);
        let len = route_len((-10.0, 0.0), &path);
        assert!(
            len < 42.0,
            "gap {gap}: the route goes through the gate, not round the wall: {len:.1} m {path:?}"
        );
        w.apply_commands(
            0,
            &[SimCommand::Move {
                squad_id: t70,
                x: 30.0,
                z: 0.0,
                facing: None,
            }],
        );
        let mut arrived = None;
        for tick in 0..(30 * SIM_TICK_HZ as usize) {
            w.step();
            let sq = &w.squads[&t70];
            if (8.0..12.0).contains(&sq.x) {
                assert!(
                    sq.z.abs() < gap * 0.5,
                    "gap {gap}: crossed the wall line outside the gate at z {}",
                    sq.z
                );
            }
            if dist_sq(sq.x, sq.z, 30.0, 0.0) < 9.0 {
                arrived = Some(tick);
                break;
            }
        }
        assert!(
            arrived.is_some(),
            "gap {gap}: the T-70 never got through, it stands at ({}, {})",
            w.squads[&t70].x,
            w.squads[&t70].z
        );
        // The gate is for everyone: infantry with Auto-Vault off walk through it too.
        let foot = w
            .nav
            .find_path_for(-10.0, 0.0, 30.0, 0.0, NavAgent::Infantry);
        assert!(
            route_len((-10.0, 0.0), &foot) < 42.0,
            "gap {gap}: infantry use the gate: {foot:?}"
        );
    }
    // With no gate the same wall sends the T-70 round its end.
    let (map, _) = wall_map("rough_m_01", 10.0, 9);
    let w = world_on(map, Faction::Soviet, Faction::Wehrmacht);
    let path = w
        .nav
        .find_path_for(-10.0, 0.0, 30.0, 0.0, NavAgent::LightTracked);
    assert!(route_len((-10.0, 0.0), &path) > 50.0, "{path:?}");
}

fn live_langres() -> Option<(crate::combat::veterancy_and_ballistics_tests::Live, ScenarioMap)> {
    let lv = crate::combat::veterancy_and_ballistics_tests::live()?;
    let map = ScenarioMap::load_from_vfs(&lv.vfs, "(2-4)_langres/langres").ok()?;
    Some((lv, map))
}

/// BUG-165 gate on the installed game: [`poz2_map::RETAIL_WALL_PROPS`] is exactly the
/// environment and gameplay blueprints with `wall_ext` or `vaultable_ext` and
/// `impass_ext/land`, with their `simbox/scale` and whether they carry `vaultable_ext`.
#[test]
fn live_m60_wall_table_matches_the_archive() {
    use poz2_rgd::{RgdFile, RgdValue};
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let mut seen = std::collections::BTreeSet::new();
    let mut others = std::collections::BTreeSet::new();
    for e in lv.vfs.iter() {
        let p = e.vfs_path.as_str();
        if !(p.starts_with("attrib/ebps/environment/") || p.starts_with("attrib/ebps/gameplay/"))
            || !p.ends_with(".rgd")
        {
            continue;
        }
        let Some(rgd) = lv.vfs.read(p).ok().and_then(|b| RgdFile::parse(&b).ok()) else {
            continue;
        };
        let r = &rgd.root;
        let vaultable = r.get("vaultable_ext").is_some();
        let land = r
            .get_path(&["impass_ext", "land"])
            .and_then(RgdValue::as_bool)
            .unwrap_or(false);
        if !(vaultable || r.get("wall_ext").is_some()) || !land {
            others.insert(poz2_map::walls::prop_stem(p));
            continue;
        }
        let scale = |axis: &str| {
            r.get_path(&["entity_blueprint_ext", "simbox", "scale", axis])
                .and_then(|v| v.as_f32().or_else(|| v.as_i32().map(|n| n as f32)))
                .unwrap_or_else(|| panic!("{p}: simbox scale {axis}"))
        };
        let row = poz2_map::retail_wall_prop(p)
            .unwrap_or_else(|| panic!("{p} is missing from RETAIL_WALL_PROPS"));
        assert_eq!(row.vaultable, vaultable, "{p}");
        for (got, want, axis) in [
            (row.half_len, scale("x"), "x"),
            (row.half_depth, scale("z"), "z"),
            (row.half_height, scale("y"), "y"),
        ] {
            assert!(
                (got - want).abs() < 1e-3,
                "{p}: simbox {axis} {got} vs retail {want}"
            );
        }
        seen.insert(row.stem.to_string());
    }
    assert_eq!(
        seen.len(),
        poz2_map::RETAIL_WALL_PROPS.len(),
        "rows retail no longer has"
    );
    // Maps name a prop by its file stem: no other blueprint may share a wall's.
    let shared: Vec<&String> = seen.intersection(&others).collect();
    assert!(
        shared.is_empty(),
        "stems that are a wall in one folder and not in another: {shared:?}"
    );
    assert_eq!(
        poz2_map::RETAIL_WALL_PROPS.iter().filter(|r| r.4).count(),
        69
    );
}

/// BUG-178 on the installed game: a T-70 routes and drives into BOTH Langres bases from the
/// road gate on each base's walled side and from every capture point on the map.
///
/// The west base (HQ at (-124, 56)) is closed to the north by a `rough_m_01` stone wall
/// whose road gate sits between two `rough_m_gate_post_01` posts at (-113.9, 17.6) and
/// (-106.7, 19.6); the east base (HQ at (77, -44)) has its gate between posts at
/// (51.2, -15.4) and (45.0, -24.1). A T-70 is retail light crush: it cannot crush either
/// wall, so a closed gate sent it round the whole base.
#[test]
fn live_langres_t70_drives_into_both_bases_by_every_approach() {
    let Some((lv, map)) = live_langres() else {
        return;
    };
    let points: Vec<(f32, f32)> = map
        .info
        .points
        .iter()
        .filter(|p| !p.ebp_name.starts_with("starting_position"))
        .map(|p| (p.x, p.y))
        .collect();
    assert!(
        points.len() >= 15,
        "Langres' capture points: {}",
        points.len()
    );
    // (who owns the base, a spot inside it, a spot on the road outside its gate)
    let bases = [
        (1usize, (-116.0f32, 48.0f32), (-106.0f32, 4.0f32)),
        (0usize, (66.0, -40.0), (40.0, -12.0)),
    ];
    let mut drives = 0;
    for (owner, goal, gate_road) in bases {
        let players = if owner == 1 {
            vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)]
        } else {
            vec![(0, Faction::Wehrmacht), (1, Faction::Soviet)]
        };
        let mut w = SimWorld::from_map_with_setup(
            map.clone(),
            lv.db.clone(),
            &MatchSetup { seed: 60, players },
        );
        let hq = (w.players[owner].hq_x, w.players[owner].hq_z);
        assert!(
            dist_sq(hq.0, hq.1, goal.0, goal.1) < 25.0 * 25.0,
            "the goal is inside player {owner}'s base at {hq:?}"
        );
        let me = (1 - owner) as PlayerId;
        let t70 = w
            .spawn_blueprint(me, variant_blueprint(&w.stats, UnitVariant::T70))
            .unwrap();
        let agent = w.squads[&t70].nav_agent();
        assert_eq!(agent, NavAgent::LightTracked);
        let speed = w.squads[&t70].speed;
        // Through the gate, not round the base.
        let straight = dist_sq(gate_road.0, gate_road.1, goal.0, goal.1).sqrt();
        let through = route_len(
            gate_road,
            &w.nav
                .find_path_for(gate_road.0, gate_road.1, goal.0, goal.1, agent),
        );
        assert!(
            through <= straight * 1.2,
            "base {owner}: the gate route is {through:.0} m for {straight:.0} m straight"
        );
        for &start in std::iter::once(&gate_road).chain(points.iter()) {
            put(&mut w, t70, start.0, start.1);
            let path = w.nav.find_path_for(start.0, start.1, goal.0, goal.1, agent);
            let end = path.last().copied().unwrap_or(start);
            assert!(
                dist_sq(end.0, end.1, goal.0, goal.1) < 1.0,
                "base {owner} from {start:?}: the route ends at {end:?}"
            );
            let len = route_len(start, &path);
            w.apply_commands(
                me,
                &[SimCommand::Move {
                    squad_id: t70,
                    x: goal.0,
                    z: goal.1,
                    facing: None,
                }],
            );
            let budget = ((len / speed) * 1.8 + 20.0) * SIM_TICK_HZ as f32;
            let mut arrived = false;
            for _ in 0..budget as usize {
                w.step();
                let sq = w.squads.get_mut(&t70).expect("the T-70 lives");
                // The base's bunkers shoot; this test is about the drive.
                let hp = sq.hp_per_model;
                sq.model_hps.iter_mut().for_each(|h| *h = hp);
                sq.current_model_hp = hp;
                if dist_sq(sq.x, sq.z, goal.0, goal.1) < 16.0 {
                    arrived = true;
                    break;
                }
            }
            let sq = &w.squads[&t70];
            assert!(
                arrived,
                "base {owner} from {start:?}: a {len:.0} m route, and the T-70 stands at ({:.1}, {:.1})",
                sq.x, sq.z
            );
            drives += 1;
        }
    }
    assert!(drives >= 32, "{drives} drives");
}

/// BUG-165 on the installed game: with walls stopping infantry, every capture point and
/// both bases on Langres stay reachable on foot (Auto-Vault off), and squads walking between
/// them never step through a wall piece.
#[test]
fn live_langres_infantry_reach_every_point_and_never_cross_a_wall() {
    let Some((lv, map)) = live_langres() else {
        return;
    };
    let mut w = SimWorld::from_map_with_setup(
        map,
        lv.db.clone(),
        &MatchSetup {
            seed: 60,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
    );
    let walls = w.nav.foot_walls().len();
    assert!(walls > 100, "Langres' fences and walls: {walls}");
    assert!(
        w.nav.foot_walls().iter().any(|p| p.vaultable)
            && w.nav.foot_walls().iter().any(|p| !p.vaultable)
    );
    let hq0 = (w.players[0].hq_x + 10.0, w.players[0].hq_z);
    let reach = w.nav.reach_from_for(hq0.0, hq0.1, NavAgent::Infantry);
    let points: Vec<(f32, f32)> = w.points.iter().map(|p| (p.x, p.z)).collect();
    for &(x, z) in &points {
        assert!(
            reach.contains(x, z),
            "no way on foot to the point at ({x:.0}, {z:.0})"
        );
    }
    assert!(
        reach.contains(w.players[1].hq_x + 10.0, w.players[1].hq_z),
        "no way on foot into the other base"
    );
    // Three squads walk a tour of the points, one leg after another.
    let ids: Vec<SquadId> = (0..3)
        .map(|i| {
            squad(
                &mut w,
                0,
                SquadRole::LineInfantry,
                hq0.0,
                hq0.1 + 4.0 * i as f32,
            )
        })
        .collect();
    let mut legs = 0;
    for (k, &id) in ids.iter().enumerate() {
        for &goal in points.iter().skip(k).step_by(5) {
            let walk = walk_checked_near(&mut w, id, goal, 150 * SIM_TICK_HZ as usize, false, 4.0);
            assert!(
                walk.arrived.is_some(),
                "squad {id} never reached {goal:?}: it stands at ({:.1}, {:.1})",
                w.squads[&id].x,
                w.squads[&id].z
            );
            assert!(!walk.vaulted);
            legs += 1;
        }
    }
    assert!(legs >= 9, "{legs} legs");
}

/// One levelled decision round for every AI (as `ai_levels_tests` drives them).
pub(crate) fn drive_ais(w: &mut SimWorld, ais: &mut [crate::TacticalAiController]) {
    let mut all = Vec::new();
    for (pid, ai) in ais.iter_mut().enumerate() {
        if ai.thinks_at(w.tick) {
            let obs = w.observe(pid as PlayerId);
            all.push((pid as PlayerId, ai.decide(&obs)));
        }
    }
    for (pid, cmds) in all {
        w.apply_commands(pid, &cmds);
    }
}

pub(crate) fn level_ais(w: &SimWorld, level: u8) -> Vec<crate::TacticalAiController> {
    w.players
        .iter()
        .map(|p| crate::TacticalAiController::new_with_level(p.id, level))
        .collect()
}

/// BUG-165 soak on the installed game: two level-12 AIs fight over Langres for eight
/// minutes (fights, retreats, garrisons, grenades, pushes), and no soldier on foot ever
/// walks to the far side of a fence or wall. Auto-Vault is off, as it is by default.
/// A step of more than 2.5 m is not a walk (a squad leaving a house or a transport).
#[test]
fn live_langres_ai_match_never_walks_infantry_through_a_wall() {
    let Some((lv, map)) = live_langres() else {
        return;
    };
    let mut w = SimWorld::from_map_with_setup(
        map,
        lv.db.clone(),
        &MatchSetup {
            seed: 61,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
    );
    let mut ais = level_ais(&w, 12);
    let mut prev: BTreeMap<SquadId, (bool, Vec<(f32, f32)>)> = BTreeMap::new();
    let mut steps = 0u64;
    let mut crossings: Vec<String> = Vec::new();
    while w.tick < 8 * 60 * SIM_TICK_HZ as u64 && w.winner_team.is_none() {
        drive_ais(&mut w, &mut ais);
        w.step();
        let mut now = BTreeMap::new();
        for sq in w
            .squads
            .values()
            .filter(|s| !s.role.is_vehicle() && s.models > 0)
        {
            // BUG-499: a squad called in walks through the scenery along the map's edge.
            let walks_on = w.m21.walk_ons.contains_key(&sq.id);
            let inside = sq.garrisoned_in.is_some() || sq.boarded_in.is_some() || walks_on;
            let mut pts = vec![(sq.x, sq.z)];
            pts.extend(
                sq.slot_offsets
                    .iter()
                    .take(sq.models as usize)
                    .map(|o| (sq.x + o.0, sq.z + o.1)),
            );
            if let Some((was_inside, before)) = prev.get(&sq.id) {
                let hops = w.m60.vault_pass.contains_key(&sq.id) || w.is_vaulting(sq.id);
                if !inside && !*was_inside && before.len() == pts.len() {
                    for (i, (a, b)) in before.iter().zip(pts.iter()).enumerate() {
                        if dist_sq(a.0, a.1, b.0, b.1) > 2.5 * 2.5 {
                            continue;
                        }
                        steps += 1;
                        if w.nav.foot_step_crosses_for(*a, *b, hops) && crossings.len() < 12 {
                            crossings.push(format!(
                                "tick {} {} (squad {}, {} {i}) {a:?} -> {b:?} retreating {} order {:?}",
                                w.tick,
                                sq.display_name,
                                sq.id,
                                if i == 0 { "centre" } else { "man" },
                                sq.retreating,
                                sq.order
                            ));
                        }
                    }
                }
            }
            now.insert(sq.id, (inside, pts));
        }
        prev = now;
    }
    assert!(steps > 100_000, "the soak watched {steps} steps");
    assert!(
        crossings.is_empty(),
        "walked through a wall:\n{}",
        crossings.join("\n")
    );
}

// =======================================================================================
// BUG-173: rifle grenades
// =======================================================================================

fn open_world(f0: Faction, f1: Faction) -> SimWorld {
    let mut w = world_on(gameplay_tests::test_map(false), f0, f1);
    for p in &mut w.players {
        p.resources.munitions = 500.0;
    }
    w
}

/// Grenadiers with Battle Phase 1 at the origin and a silent enemy squad 22 m east.
fn rifle_grenade_range(foe: Faction, role: SquadRole) -> (SimWorld, SquadId, SquadId) {
    let mut w = open_world(Faction::Wehrmacht, foe);
    w.players[0].faction_techs.insert(FactionTech::BattlePhase1);
    let gren = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
    w.squads.get_mut(&gren).unwrap().hold_fire = true;
    let target = squad(&mut w, 1, role, 22.0, 0.0);
    w.squads.get_mut(&target).unwrap().hold_fire = true;
    for _ in 0..16 {
        w.step();
    }
    (w, gren, target)
}

/// BUG-173: a rifle grenade ordered onto a standing squad's position killed nobody: the
/// blast went off in the gap between the two middle files, 0.95 m from the nearest man and
/// outside the retail 0.75 m full-damage band. It now lands on a man and kills him.
#[test]
fn a_rifle_grenade_thrown_at_a_squad_kills() {
    for (foe, role, men) in [
        (Faction::Soviet, SquadRole::Pioneer, 4u32),
        (Faction::Soviet, SquadRole::LineInfantry, 6),
        (Faction::UsForces, SquadRole::LineInfantry, 5),
    ] {
        let (mut w, gren, target) = rifle_grenade_range(foe, role);
        assert_eq!(w.squads[&target].models, men);
        let (cx, cz) = (w.squads[&target].x, w.squads[&target].z);
        let aim = w.m60_grenade_aim(gren, cx, cz);
        let on_a_man = w.squads[&target]
            .slot_offsets
            .iter()
            .any(|o| dist_sq(cx + o.0, cz + o.1, aim.0, aim.1) < 1e-6);
        assert!(on_a_man, "{role:?}: aimed at {aim:?}");
        let hp_before: f32 = w.squads[&target].model_hps.iter().sum();
        w.apply_commands(
            0,
            &[SimCommand::ThrowGrenade {
                squad_id: gren,
                x: cx,
                z: cz,
            }],
        );
        assert!(
            w.squads[&gren].pending_throw.is_some(),
            "{role:?}: the throw was accepted"
        );
        for _ in 0..(6 * SIM_TICK_HZ) {
            w.step();
        }
        let sq = &w.squads[&target];
        let lost = hp_before - sq.model_hps.iter().take(sq.models as usize).sum::<f32>();
        assert!(sq.models < men, "{role:?}: nobody died: {:?}", sq.model_hps);
        // Retail damage 80 on the man it hits, plus the falloff bands on his neighbours.
        assert!(lost >= 100.0, "{role:?}: the squad lost {lost} hp");
    }
}

/// BUG-173: a direct hit on a clustered 4-man squad. Retail `aoe`: damage 80 out to 0.75 m,
/// no cap on members hit (`damage_max_members_per_squad` -1), no scatter. Four 80 hp men
/// standing within 0.75 m of the man it lands on all die.
#[test]
fn a_rifle_grenade_on_a_clustered_four_man_squad_wipes_it() {
    let (mut w, gren, target) = rifle_grenade_range(Faction::Soviet, SquadRole::Pioneer);
    assert_eq!(w.squads[&target].models, 4);
    assert!(
        w.squads[&target]
            .model_hps
            .iter()
            .all(|&h| (h - 80.0).abs() < 0.01),
        "{:?}",
        w.squads[&target].model_hps
    );
    // Held close: each man still takes one stride outward before the round lands.
    let cluster = vec![(0.15, 0.15), (0.35, 0.15), (0.15, 0.35), (0.35, 0.35)];
    let hold = |w: &mut SimWorld| {
        if let Some(sq) = w.squads.get_mut(&target) {
            sq.slot_offsets = cluster.clone();
            sq.slot_goal_offsets = cluster.clone();
        }
    };
    hold(&mut w);
    let (cx, cz) = (w.squads[&target].x, w.squads[&target].z);
    w.apply_commands(
        0,
        &[SimCommand::ThrowGrenade {
            squad_id: gren,
            x: cx + 0.25,
            z: cz + 0.25,
        }],
    );
    assert!(w.squads[&gren].pending_throw.is_some());
    for _ in 0..(6 * SIM_TICK_HZ) {
        hold(&mut w);
        w.step();
    }
    let left = w.squads.get(&target).map_or(0, |s| s.models);
    assert_eq!(
        left,
        0,
        "survivors: {:?}",
        w.squads.get(&target).map(|s| s.model_hps.clone())
    );
}

/// BUG-173: the aim only moves onto a man the thrower's team can see, and only from close
/// by: a grenade on open ground or on a vehicle goes where it was ordered.
#[test]
fn a_grenade_aim_snaps_only_onto_a_seen_soldier_nearby() {
    let (mut w, gren, target) = rifle_grenade_range(Faction::Soviet, SquadRole::Pioneer);
    let (cx, cz) = (w.squads[&target].x, w.squads[&target].z);
    assert_eq!(w.m60_grenade_aim(gren, cx, cz + 12.0), (cx, cz + 12.0));
    assert_eq!(w.m60_grenade_aim(gren, 5.0, 5.0), (5.0, 5.0));
    // Out of sight (the grenadiers moved 150 m away): no snap.
    put(&mut w, gren, -120.0, -100.0);
    for _ in 0..8 {
        w.step();
    }
    assert!(!w.is_point_revealed_to_team(0, cx, cz));
    assert_eq!(w.m60_grenade_aim(gren, cx, cz), (cx, cz));
}

/// BUG-173 on the installed game: the retail rifle grenade the sim copies.
#[test]
fn live_rifle_grenade_matches_the_archive() {
    use poz2_rgd::RgdFile;
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let path =
        "attrib/weapon/axis/explosive_weapons/grenade/grenadier_kar_98k_rifle_grenade_mp.rgd";
    let rgd = RgdFile::parse(&lv.vfs.read(path).expect("the rifle grenade weapon")).expect("rgd");
    let f = |p: &[&str]| {
        rgd.root
            .get_path(p)
            .and_then(|v| v.as_f32().or_else(|| v.as_i32().map(|n| n as f32)))
            .unwrap_or_else(|| panic!("{p:?}"))
    };
    let w = &["weapon_bag"];
    let at = |rest: &[&str]| f(&[w, rest].concat());
    assert_eq!(at(&["damage", "max"]), 80.0);
    assert_eq!(at(&["damage", "min"]), 80.0);
    assert_eq!(at(&["area_effect", "area_info", "radius"]), 3.0);
    assert_eq!(at(&["area_effect", "distance", "near"]), 0.75);
    assert_eq!(at(&["area_effect", "distance", "mid"]), 1.5);
    assert_eq!(at(&["area_effect", "distance", "far"]), 2.25);
    assert_eq!(at(&["area_effect", "damage", "near"]), 1.0);
    assert_eq!(at(&["area_effect", "damage", "mid"]), 0.75);
    assert_eq!(at(&["area_effect", "damage", "far"]), 0.25);
    assert_eq!(at(&["area_effect", "damage_max_members_per_squad"]), -1.0);
    assert_eq!(at(&["range", "min"]), 15.0);
    assert_eq!(at(&["range", "max"]), 30.0);
    // The sim's copy.
    let g = squad_grenade(Faction::Wehrmacht, SquadRole::LineInfantry)
        .expect("the Grenadier rifle grenade");
    assert_eq!(g.payload, GrenadePayload::RifleGrenade);
    assert_eq!(g.range, 30.0);
}

// =======================================================================================
// BUG-177: shift-queued captures
// =======================================================================================

/// The test map with three neutral strategic points A, B and C in a row.
fn three_point_world() -> (SimWorld, [PointId; 3]) {
    let mut map = gameplay_tests::test_map(false);
    map.info
        .points
        .retain(|p| p.ebp_name.starts_with("starting_position"));
    for x in [-40.0f32, 0.0, 40.0] {
        map.info.points.push(poz2_map::MapPoint {
            x,
            y: 30.0,
            owner_id: -1,
            ebp_name: "territory_point_mp".into(),
        });
    }
    let w = world_on(map, Faction::Soviet, Faction::Wehrmacht);
    let id_at = |x: f32| {
        w.points
            .iter()
            .find(|p| (p.x - x).abs() < 0.1 && (p.z - 30.0).abs() < 0.1)
            .expect("the point")
            .id
    };
    let ids = [id_at(-40.0), id_at(0.0), id_at(40.0)];
    (w, ids)
}

/// BUG-177: Shift-queued captures A, B, C run one after another, and the squad stays in
/// each circle until that point is its team's before it walks to the next. Both forms of
/// the shift-queue are checked: the typed `QueueOrder` the client sends and `Queued`.
#[test]
fn shift_queued_captures_wait_for_each_point() {
    for typed in [true, false] {
        let (mut w, pts) = three_point_world();
        let id = squad(&mut w, 0, SquadRole::LineInfantry, -70.0, 30.0);
        let queue = |squad_id, point_id| {
            if typed {
                SimCommand::QueueOrder {
                    squad_id,
                    order: crate::protocol::QueuedOrder::Capture { point_id },
                }
            } else {
                SimCommand::Queued(Box::new(SimCommand::Capture { squad_id, point_id }))
            }
        };
        w.apply_commands(
            0,
            &[
                SimCommand::Capture {
                    squad_id: id,
                    point_id: pts[0],
                },
                queue(id, pts[1]),
                queue(id, pts[2]),
            ],
        );
        assert_eq!(w.squads[&id].capturing_point, Some(pts[0]));
        assert_eq!(w.squads[&id].order_queue.len(), 2, "B and C wait behind A");
        let owned = |w: &SimWorld, p: PointId| {
            w.points.iter().find(|q| q.id == p).unwrap().owner_team == Some(0)
        };
        let pos = |w: &SimWorld, p: PointId| {
            w.points
                .iter()
                .find(|q| q.id == p)
                .map(|q| (q.x, q.z))
                .unwrap()
        };
        let mut captured_at = [None; 3];
        for tick in 0..(180 * SIM_TICK_HZ as usize) {
            w.step();
            let sq = &w.squads[&id];
            for k in 0..3 {
                if captured_at[k].is_none() && owned(&w, pts[k]) {
                    captured_at[k] = Some(tick);
                }
            }
            // Until a point is taken the squad is on its way to it or inside its circle:
            // never past it toward the next one.
            for k in 0..3 {
                if captured_at[k].is_none() && (0..k).all(|j| captured_at[j].is_some()) {
                    let (px, _) = pos(&w, pts[k]);
                    assert!(
                        sq.x <= px + 10.0,
                        "typed {typed} tick {tick}: left point {k} at x {px} uncaptured, squad at x {}",
                        sq.x
                    );
                    assert_ne!(
                        sq.capturing_point,
                        pts.get(k + 1).copied(),
                        "typed {typed} tick {tick}: went for the next point early"
                    );
                    break;
                }
            }
            if captured_at[2].is_some() {
                break;
            }
        }
        let [a, b, c] = captured_at;
        assert!(
            a.is_some() && b.is_some() && c.is_some(),
            "typed {typed}: captured at {captured_at:?}"
        );
        assert!(a < b && b < c, "typed {typed}: in order, {captured_at:?}");
        // A strategic point takes the retail 15 s on top of the 40 m walk between points.
        assert!(
            b.unwrap() - a.unwrap() >= 15 * SIM_TICK_HZ as usize,
            "typed {typed}: {captured_at:?}"
        );
        assert!(w.squads[&id].order_queue.is_empty() && w.squads[&id].capturing_point.is_none());
    }
}

/// BUG-177: fire on the capturing squad does not make it give up the point and run down
/// its queue, and a queued capture of a point the team already holds is skipped at once.
#[test]
fn a_queued_capture_survives_a_firefight_and_skips_an_owned_point() {
    let (mut w, pts) = three_point_world();
    let id = squad(&mut w, 0, SquadRole::LineInfantry, -52.0, 30.0);
    // B is already ours.
    {
        let b = w.points.iter_mut().find(|p| p.id == pts[1]).unwrap();
        b.owner_team = Some(0);
        b.capture_progress = 1.0;
    }
    let foe = squad(&mut w, 1, SquadRole::LineInfantry, -40.0, 62.0);
    let q = |point_id| SimCommand::QueueOrder {
        squad_id: id,
        order: crate::protocol::QueuedOrder::Capture { point_id },
    };
    w.apply_commands(
        0,
        &[
            SimCommand::Capture {
                squad_id: id,
                point_id: pts[0],
            },
            q(pts[1]),
            q(pts[2]),
        ],
    );
    let mut shot_at = false;
    for _ in 0..(12 * SIM_TICK_HZ) {
        w.step();
        shot_at |= w.squads.get(&id).is_some_and(|s| {
            s.model_hps
                .iter()
                .take(s.models as usize)
                .any(|&h| h < s.hp_per_model)
        });
        let Some(sq) = w.squads.get(&id) else { break };
        if !sq.retreating {
            assert!(
                sq.capturing_point == Some(pts[0])
                    || w.points
                        .iter()
                        .any(|p| p.id == pts[0] && p.owner_team == Some(0)),
                "gave up A under fire"
            );
        }
    }
    assert!(shot_at, "the enemy squad opened fire");
    // The enemy goes; A falls, B (already ours) is skipped, C is taken.
    w.squads.remove(&foe);
    for _ in 0..(120 * SIM_TICK_HZ) {
        w.step();
    }
    let owner = |p: PointId| w.points.iter().find(|q| q.id == p).unwrap().owner_team;
    assert_eq!(
        (owner(pts[0]), owner(pts[1]), owner(pts[2])),
        (Some(0), Some(0), Some(0))
    );
}

// =======================================================================================
// M60b (JD: "if shift clicking, and the squad will b capping on one obj, be sure to wait
// until cap is done to move on the the next cmd in the chain")
// =======================================================================================

fn point(w: &SimWorld, id: PointId) -> &CapturePoint {
    w.points.iter().find(|p| p.id == id).expect("the point")
}

/// Step until the chain is done or `secs` run out; returns the tick `pt` became fully
/// ours (if it did) and the first tick the squad, having reached the circle, stood more
/// than 14 m off `pt` again.
fn run_chain(
    w: &mut SimWorld,
    id: SquadId,
    pt: PointId,
    secs: usize,
) -> (Option<usize>, Option<usize>) {
    let mut held_at = None;
    let mut left_at = None;
    let mut arrived = false;
    for tick in 0..(secs * SIM_TICK_HZ as usize) {
        w.step();
        if held_at.is_none() && point_fully_held_by(point(w, pt), 0) {
            held_at = Some(tick);
        }
        let sq = &w.squads[&id];
        let p = point(w, pt);
        arrived |= dist_sq(sq.x, sq.z, p.x, p.z) <= POINT_CAPTURE_RADIUS_M * POINT_CAPTURE_RADIUS_M;
        if arrived && left_at.is_none() && dist_sq(sq.x, sq.z, p.x, p.z) > 14.0 * 14.0 {
            left_at = Some(tick);
        }
        if held_at.is_some()
            && left_at.is_some()
            && sq.order_queue.is_empty()
            && !SimWorld::squad_has_active_order(sq)
        {
            break;
        }
    }
    (held_at, left_at)
}

/// Case 1: a capture order on A, then Shift+move (and Shift+capture) elsewhere: the squad
/// stays on A until it is fully ours, then goes on.
#[test]
fn m60b_shift_move_after_a_capture_waits_for_the_cap() {
    let (mut w, pts) = three_point_world();
    let id = squad(&mut w, 0, SquadRole::LineInfantry, -55.0, 30.0);
    let next = SimCommand::QueueOrder {
        squad_id: id,
        order: crate::protocol::QueuedOrder::Move {
            x: -40.0,
            z: -20.0,
            facing: None,
        },
    };
    w.apply_commands(
        0,
        &[
            SimCommand::Capture {
                squad_id: id,
                point_id: pts[0],
            },
            next,
        ],
    );
    assert_eq!(
        w.squads[&id].order_queue.len(),
        1,
        "the move waits behind the capture"
    );
    let (held, left) = run_chain(&mut w, id, pts[0], 90);
    let (held, left) = (held.expect("A is taken"), left.expect("the squad moves on"));
    assert!(
        left > held,
        "left A at tick {left} before it was held at tick {held}"
    );
    let sq = &w.squads[&id];
    assert!(
        dist_sq(sq.x, sq.z, -40.0, -20.0) < 8.0 * 8.0,
        "the queued move ran: squad at ({}, {})",
        sq.x,
        sq.z
    );
}

/// Case 1b: a capture order on our own point that the enemy half drained ends only when
/// the meter is full again, not the moment the squad arrives.
#[test]
fn m60b_recapping_our_drained_point_waits_for_a_full_meter() {
    let (mut w, pts) = three_point_world();
    {
        let a = w.points.iter_mut().find(|p| p.id == pts[0]).unwrap();
        a.owner_team = Some(0);
        a.capture_progress = 0.4;
    }
    let id = squad(&mut w, 0, SquadRole::LineInfantry, -45.0, 30.0);
    let next = SimCommand::Queued(Box::new(SimCommand::Move {
        squad_id: id,
        x: -40.0,
        z: -20.0,
        facing: None,
    }));
    w.apply_commands(
        0,
        &[
            SimCommand::Capture {
                squad_id: id,
                point_id: pts[0],
            },
            next,
        ],
    );
    let (held, left) = run_chain(&mut w, id, pts[0], 60);
    let (held, left) = (held.expect("A refills"), left.expect("the squad moves on"));
    assert!(
        left > held,
        "left A at tick {left}, refilled at tick {held}"
    );
    assert!(
        held >= 5 * SIM_TICK_HZ as usize,
        "0.4 -> 1.0 takes most of the 15 s cap, got tick {held}"
    );
}

/// Case 2: a plain move that ends inside a neutral circle, with a Shift+move after it:
/// the squad caps the point it stopped on before it walks on.
#[test]
fn m60b_a_move_that_stops_on_a_point_caps_it_before_the_queue_runs() {
    let (mut w, pts) = three_point_world();
    let id = squad(&mut w, 0, SquadRole::LineInfantry, -60.0, 30.0);
    let next = SimCommand::Queued(Box::new(SimCommand::Move {
        squad_id: id,
        x: -40.0,
        z: -20.0,
        facing: None,
    }));
    w.apply_commands(
        0,
        &[
            SimCommand::Move {
                squad_id: id,
                x: -42.0,
                z: 31.0,
                facing: None,
            },
            next,
        ],
    );
    let (held, left) = run_chain(&mut w, id, pts[0], 90);
    let (held, left) = (held.expect("A is taken"), left.expect("the squad moves on"));
    assert!(
        left > held,
        "left A at tick {left} before it was held at tick {held}"
    );
}

/// Case 3: a squad standing idle on a neutral point (capping it on its own) given a
/// Shift+move keeps capping; the move waits in the queue until the point is ours.
#[test]
fn m60b_shift_order_on_an_idle_capping_squad_waits_for_the_cap() {
    let (mut w, pts) = three_point_world();
    let id = squad(&mut w, 0, SquadRole::LineInfantry, -40.0, 31.0);
    for _ in 0..(3 * SIM_TICK_HZ) {
        w.step();
    }
    assert_eq!(
        point(&w, pts[0]).capturing_team,
        Some(0),
        "auto-capping on its own"
    );
    assert!(w.squads[&id].capturing_point.is_none(), "no order yet");
    let next = SimCommand::QueueOrder {
        squad_id: id,
        order: crate::protocol::QueuedOrder::Move {
            x: -40.0,
            z: -20.0,
            facing: None,
        },
    };
    w.apply_commands(0, &[next]);
    let sq = &w.squads[&id];
    assert_eq!(
        sq.capturing_point,
        Some(pts[0]),
        "the idle cap became the current order"
    );
    assert_eq!(sq.order_queue.len(), 1, "the Shift move waits");
    assert!(sq.target_pos.is_none(), "and has not started");
    let (held, left) = run_chain(&mut w, id, pts[0], 60);
    let (held, left) = (held.expect("A is taken"), left.expect("the squad moves on"));
    assert!(
        left > held,
        "left A at tick {left} before it was held at tick {held}"
    );
}

/// Case 3, the other side: an idle squad on a point its team already holds at 100% (or
/// one locked by an enemy cache) has nothing to wait for; its Shift order runs at once.
#[test]
fn m60b_shift_order_on_a_held_point_runs_at_once() {
    let (mut w, pts) = three_point_world();
    {
        let a = w.points.iter_mut().find(|p| p.id == pts[0]).unwrap();
        a.owner_team = Some(0);
        a.capture_progress = 1.0;
    }
    let id = squad(&mut w, 0, SquadRole::LineInfantry, -40.0, 31.0);
    w.step();
    let next = SimCommand::Queued(Box::new(SimCommand::Move {
        squad_id: id,
        x: -40.0,
        z: -20.0,
        facing: None,
    }));
    w.apply_commands(0, &[next]);
    let sq = &w.squads[&id];
    assert!(sq.capturing_point.is_none());
    assert!(
        sq.order_queue.is_empty() && sq.target_pos.is_some(),
        "the move started at once"
    );
    // An idle squad anywhere off a point never adopts a capture.
    let far = squad(&mut w, 0, SquadRole::LineInfantry, -20.0, 0.0);
    assert_eq!(w.idle_auto_capture_point(&w.squads[&far]), None);
    let on_b = squad(&mut w, 0, SquadRole::LineInfantry, 1.0, 30.0);
    assert_eq!(w.idle_auto_capture_point(&w.squads[&on_b]), Some(pts[1]));
}

// =======================================================================================
// BUG-166: order targets stay on the map
// =======================================================================================

/// Every place a squad, a building or a shell is headed for.
fn headed_points(w: &SimWorld) -> Vec<(String, f32, f32)> {
    let mut out = Vec::new();
    for s in w.squads.values() {
        out.push((format!("squad {} position", s.id), s.x, s.z));
        if let Some(t) = s.target_pos {
            out.push((format!("squad {} target", s.id), t.0, t.1));
        }
        for wp in &s.waypoints {
            out.push((format!("squad {} waypoint", s.id), wp.0, wp.1));
        }
        if let Some(b) = s.pending_barrage {
            out.push((format!("squad {} barrage", s.id), b.0, b.1));
        }
        if let Some(t) = &s.pending_throw {
            out.push((format!("squad {} throw", s.id), t.target_x, t.target_z));
        }
        match s.order {
            OrderKind::AttackMove { x, z }
            | OrderKind::AttackGround { x, z }
            | OrderKind::ReverseMove { x, z } => {
                out.push((format!("squad {} order", s.id), x, z));
            }
            _ => {}
        }
        for q in &s.order_queue {
            if let SimCommand::Move { x, z, .. }
            | SimCommand::AttackMove { x, z, .. }
            | SimCommand::ReverseMove { x, z, .. } = q
            {
                out.push((format!("squad {} queued order", s.id), *x, *z));
            }
        }
    }
    for b in &w.buildings {
        out.push((format!("building {}", b.id), b.x, b.z));
        if let Some(r) = b.rally_point {
            out.push((format!("building {} rally", b.id), r.0, r.1));
        }
    }
    for d in &w.field_defenses {
        out.push((format!("defense {}", d.id), d.x, d.z));
    }
    for g in &w.grenades {
        out.push((format!("grenade {}", g.id), g.target_x, g.target_z));
    }
    out
}

fn assert_on_the_map(w: &SimWorld, what: &str) {
    let (hw, hh) = w.playable_half_extents();
    for (name, x, z) in headed_points(w) {
        assert!(
            x.is_finite() && z.is_finite(),
            "{what}: {name} is not a number ({x}, {z})"
        );
        assert!(
            x.abs() <= hw + 1e-3 && z.abs() <= hh + 1e-3,
            "{what}: {name} is off the map at ({x}, {z})"
        );
    }
}

/// BUG-166: an order aimed off the playable map is pulled inside it (2 m inside the rect
/// the one-way border of BUG-104 keeps squads in), whatever kind of order it is, and
/// nothing ever stands, drives, builds or lands outside afterwards.
#[test]
fn orders_aimed_off_the_map_are_pulled_inside() {
    let mut w = open_world(Faction::Soviet, Faction::Wehrmacht);
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.fuel = 2000.0;
    }
    let (hw, hh) = (w.playable_width * 0.5, w.playable_height * 0.5);
    let inset = crate::match_play::order_rules::COMMAND_CLAMP_INSET_M;
    let far = 1.0e6f32;
    let rifles = squad(&mut w, 0, SquadRole::LineInfantry, 100.0, 100.0);
    let scouts = squad(&mut w, 0, SquadRole::LineInfantry, 100.0, -100.0);
    let engineers = squad(&mut w, 0, SquadRole::Pioneer, -100.0, 100.0);
    let mortar = squad(&mut w, 0, SquadRole::Mortar, 110.0, 0.0);
    let tank = squad(&mut w, 0, SquadRole::LightTank, -100.0, -100.0);
    let hq = w
        .buildings
        .iter()
        .find(|b| b.owner == 0)
        .map(|b| b.id)
        .expect("an HQ");
    let q = |squad_id, order| SimCommand::QueueOrder { squad_id, order };
    use crate::protocol::QueuedOrder as Q;
    w.apply_commands(
        0,
        &[
            SimCommand::Move {
                squad_id: rifles,
                x: far,
                z: far,
                facing: None,
            },
            q(
                rifles,
                Q::Move {
                    x: -far,
                    z: far,
                    facing: None,
                },
            ),
            q(rifles, Q::AttackMove { x: far, z: -far }),
            SimCommand::AttackMove {
                squad_id: scouts,
                x: far,
                z: -far,
            },
            SimCommand::Queued(Box::new(SimCommand::Move {
                squad_id: scouts,
                x: 0.0,
                z: -far,
                facing: None,
            })),
            SimCommand::BuildFieldDefense {
                squad_id: engineers,
                kind: FieldDefenseKind::Sandbags,
                x: -far,
                z: far,
                yaw: 0.0,
            },
            SimCommand::Barrage {
                squad_id: mortar,
                x: far,
                z: 0.0,
            },
            SimCommand::ReverseMove {
                squad_id: tank,
                x: -far,
                z: -far,
            },
            SimCommand::SetRallyPoint {
                building_id: hq,
                x: far,
                z: far,
            },
            SimCommand::SetBuildingRallyPoint {
                building_id: hq,
                x: -far,
                z: -far,
            },
            SimCommand::BuildStructure {
                kind: BuildingKind::Barracks,
                x: far,
                z: far,
            },
            SimCommand::TacticalPing {
                kind: crate::match_play::tactical_pings::TacticalPingKind::Attack,
                x: far,
                z: far,
            },
        ],
    );
    assert_on_the_map(&w, "after the orders");
    // The orders were kept, not dropped: each squad is headed for the edge it was sent to.
    let goal = |id: SquadId| {
        w.squads[&id]
            .waypoints
            .last()
            .copied()
            .or(w.squads[&id].target_pos)
            .expect("a route")
    };
    let near_corner = |p: (f32, f32), sx: f32, sz: f32| {
        (p.0 - sx * (hw - inset)).abs() < 6.0 && (p.1 - sz * (hh - inset)).abs() < 6.0
    };
    assert!(
        near_corner(goal(rifles), 1.0, 1.0),
        "rifles go to {:?}",
        goal(rifles)
    );
    assert!(
        near_corner(goal(scouts), 1.0, -1.0),
        "scouts go to {:?}",
        goal(scouts)
    );
    assert_eq!(w.squads[&rifles].order_queue.len(), 2);
    let rally = w
        .buildings
        .iter()
        .find(|b| b.id == hq)
        .unwrap()
        .rally_point
        .expect("a rally point");
    assert!(
        rally.0.abs() <= hw - inset + 1e-3 && rally.1.abs() <= hh - inset + 1e-3,
        "{rally:?}"
    );
    for second in 0..90 {
        for _ in 0..SIM_TICK_HZ {
            w.step();
        }
        if second == 20 {
            w.apply_commands(
                0,
                &[
                    SimCommand::AttackGround {
                        squad_id: mortar,
                        x: far,
                        z: far,
                    },
                    SimCommand::ThrowGrenade {
                        squad_id: scouts,
                        x: far,
                        z: -far,
                    },
                    SimCommand::ThrowSmoke {
                        squad_id: mortar,
                        x: -far,
                        z: far,
                    },
                    SimCommand::CreepingBarrage {
                        squad_id: mortar,
                        start_x: far,
                        start_z: far,
                        end_x: -far,
                        end_z: far,
                    },
                    SimCommand::UseRetailCommanderAbility {
                        slot: 0,
                        x: far,
                        z: far,
                    },
                    SimCommand::ActivateSquadAbility {
                        squad_id: rifles,
                        ability_stem: "x".into(),
                        target_x: far,
                        target_z: far,
                        target_squad: None,
                        end_x: Some(-far),
                        end_z: Some(far),
                    },
                ],
            );
        }
        assert_on_the_map(&w, &format!("second {second}"));
    }
    // The rifles walked their whole queue along the edge of the map.
    let r = &w.squads[&rifles];
    assert!(
        near_corner((r.x, r.z), 1.0, -1.0) || !r.order_queue.is_empty() || r.target_pos.is_some(),
        "rifles ended at ({}, {})",
        r.x,
        r.z
    );
}

/// BUG-166: an order whose target is not a number (NaN, infinity) is dropped whole. It
/// used to slip through the clamp and poison the squad's position.
#[test]
fn orders_with_a_target_that_is_no_number_are_dropped() {
    let mut w = open_world(Faction::Soviet, Faction::Wehrmacht);
    let rifles = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
    let mortar = squad(&mut w, 0, SquadRole::Mortar, 10.0, 0.0);
    let hq = w
        .buildings
        .iter()
        .find(|b| b.owner == 0)
        .map(|b| b.id)
        .expect("an HQ");
    let rally_before = w.buildings.iter().find(|b| b.id == hq).unwrap().rally_point;
    let buildings_before = w.buildings.len();
    use crate::protocol::QueuedOrder as Q;
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let cmds = vec![
            SimCommand::Move {
                squad_id: rifles,
                x: bad,
                z: 0.0,
                facing: None,
            },
            SimCommand::Move {
                squad_id: rifles,
                x: 5.0,
                z: 5.0,
                facing: Some(bad),
            },
            SimCommand::AttackMove {
                squad_id: rifles,
                x: 0.0,
                z: bad,
            },
            SimCommand::ReverseMove {
                squad_id: rifles,
                x: bad,
                z: bad,
            },
            SimCommand::QueueOrder {
                squad_id: rifles,
                order: Q::Move {
                    x: bad,
                    z: 1.0,
                    facing: None,
                },
            },
            SimCommand::Queued(Box::new(SimCommand::AttackMove {
                squad_id: rifles,
                x: bad,
                z: 1.0,
            })),
            SimCommand::ThrowGrenade {
                squad_id: rifles,
                x: bad,
                z: 1.0,
            },
            SimCommand::Barrage {
                squad_id: mortar,
                x: bad,
                z: 1.0,
            },
            SimCommand::AttackGround {
                squad_id: mortar,
                x: 1.0,
                z: bad,
            },
            SimCommand::CreepingBarrage {
                squad_id: mortar,
                start_x: 30.0,
                start_z: 0.0,
                end_x: bad,
                end_z: 0.0,
            },
            SimCommand::SetRallyPoint {
                building_id: hq,
                x: bad,
                z: bad,
            },
            SimCommand::BuildFieldDefense {
                squad_id: rifles,
                kind: FieldDefenseKind::Sandbags,
                x: 3.0,
                z: 3.0,
                yaw: bad,
            },
            SimCommand::BuildStructure {
                kind: BuildingKind::Barracks,
                x: bad,
                z: 0.0,
            },
            SimCommand::UseRetailCommanderAbility {
                slot: 0,
                x: bad,
                z: 0.0,
            },
            SimCommand::ActivateSquadAbility {
                squad_id: rifles,
                ability_stem: "x".into(),
                target_x: 1.0,
                target_z: 1.0,
                target_squad: None,
                end_x: Some(bad),
                end_z: None,
            },
        ];
        for cmd in &cmds {
            assert!(!crate::match_play::order_rules::command_points_finite(cmd), "{cmd:?}");
            w.apply_commands(0, std::slice::from_ref(cmd));
        }
        for id in [rifles, mortar] {
            let sq = &w.squads[&id];
            assert!(
                !SimWorld::squad_has_active_order(sq) && sq.order_queue.is_empty(),
                "{bad}: squad {id} took an order: {:?} {:?}",
                sq.target_pos,
                sq.order
            );
        }
        assert_eq!(
            w.buildings.iter().find(|b| b.id == hq).unwrap().rally_point,
            rally_before
        );
        assert_eq!(w.buildings.len(), buildings_before, "nothing was built");
        assert!(w.field_defenses.is_empty());
    }
    for _ in 0..40 {
        w.step();
    }
    assert_on_the_map(&w, "after the bad orders");
    // A good order is still an order.
    assert!(crate::match_play::order_rules::command_points_finite(&SimCommand::Move {
        squad_id: rifles,
        x: 5.0,
        z: 5.0,
        facing: Some(1.0)
    }));
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: rifles,
            x: 5.0,
            z: 5.0,
            facing: None,
        }],
    );
    assert!(w.squads[&rifles].target_pos.is_some());
}

// =======================================================================================
// BUG-168: buildings catch fire at the retail flame damage
// =======================================================================================

fn house(id: u32, x: f32, z: f32) -> WorldBuilding {
    WorldBuilding {
        id,
        entity_id: 900_000 + id,
        x,
        z,
        radius: 5.0,
        hp: WORLD_BUILDING_HP,
        max_hp: WORLD_BUILDING_MAX_HP,
        num_slots: 6,
        num_squad_slots: 1,
        ..Default::default()
    }
}

/// An ordinary retail house smokes at 180 points of flame damage and lights at 480, and
/// `building_damage_state` reports where it stands.
#[test]
fn a_house_smokes_and_lights_at_the_retail_flame_damage() {
    let mut w = open_world(Faction::Soviet, Faction::Wehrmacht);
    w.world_buildings.push(house(1, 30.0, 60.0));
    assert_eq!(w.building_fire_thresholds(1), (480.0, 180.0));
    let cold = w.building_damage_state(1).expect("the house");
    assert_eq!(
        (cold.fire_stage, cold.flame_damage, cold.health_frac),
        (BuildingFireStage::None, 0.0, 1.0)
    );
    assert_eq!((cold.ignition_damage, cold.smoking_damage), (480.0, 180.0));
    assert!(w.building_damage_state(99).is_none());

    w.heat_building(1, 179.0, None);
    assert_eq!(
        w.building_fire_stage(1),
        BuildingFireStage::None,
        "179 of 180"
    );
    w.heat_building(1, 2.0, None);
    assert_eq!(
        w.building_fire_stage(1),
        BuildingFireStage::Smoking,
        "181 of 180"
    );
    w.heat_building(1, 297.0, None);
    let st = w.building_damage_state(1).unwrap();
    assert_eq!(st.fire_stage, BuildingFireStage::Smoking, "478 of 480");
    assert!(
        (st.flame_damage - 478.0).abs() < 0.01,
        "{}",
        st.flame_damage
    );
    assert!((st.ignition_progress - 478.0 / 480.0).abs() < 1e-4);
    assert_eq!(st.burn_secs_left, 0.0);
    w.heat_building(1, 3.0, None);
    let st = w.building_damage_state(1).unwrap();
    assert_eq!(st.fire_stage, BuildingFireStage::Burning, "481 of 480");
    assert_eq!(st.ignition_progress, 1.0);
    assert_eq!(st.burn_secs_left, BUILDING_BURN_SECS);
    assert_eq!(st.health_frac, 1.0, "the fire has not eaten into it yet");
    // The constants renderers and older tests read describe the same house.
    assert!((BUILDING_IGNITE_HEAT / BUILDING_HEAT_PER_FLAME_DAMAGE - 480.0).abs() < 1e-3);
    assert!((BUILDING_SMOKE_HEAT / BUILDING_HEAT_PER_FLAME_DAMAGE - 180.0).abs() < 1e-3);
}

/// Each retail building keeps its own thresholds: a wooden cottage smokes at 120, a brick
/// block at 240, and a stone church lights at 360.
#[test]
fn retail_buildings_keep_their_own_fire_thresholds() {
    assert_eq!(
        retail_building_fire_thresholds(
            "ebps/environment/art_ambient/buildings/plaster/plaster_2x2x2_01"
        ),
        (480.0, 180.0)
    );
    assert_eq!(
        retail_building_fire_thresholds("log_wooden_2x2x1_cottage_01"),
        (480.0, 120.0)
    );
    assert_eq!(
        retail_building_fire_thresholds("EBPS\\X\\BRICK01_3X1_01.rgd"),
        (480.0, 240.0)
    );
    assert_eq!(
        retail_building_fire_thresholds("stone02_church_3x4x3_01"),
        (360.0, 180.0)
    );
    assert_eq!(
        retail_building_fire_thresholds("forward_hq"),
        (240.0, 120.0)
    );
    for pair in RETAIL_BUILDING_FIRE_EXCEPTIONS.windows(2) {
        assert!(
            pair[0].0 < pair[1].0,
            "sorted for the binary search: {} {}",
            pair[0].0,
            pair[1].0
        );
    }
    for &(stem, ignite, smoke) in RETAIL_BUILDING_FIRE_EXCEPTIONS {
        assert!(ignite > 0.0 && smoke > 0.0 && smoke < ignite, "{stem}");
        assert_ne!(
            (ignite, smoke),
            (
                RETAIL_BUILDING_IGNITION_DAMAGE,
                RETAIL_BUILDING_SMOKING_DAMAGE
            ),
            "{stem} is no exception"
        );
    }

    // A placed stone church lights at 360 and a wooden cottage smokes at 120.
    let mut map = gameplay_tests::test_map(false);
    for (id, stem, x) in [
        (1u32, "stone02_church_3x4x3_01", 30.0),
        (2, "log_wooden_2x2x1_cottage_01", 60.0),
    ] {
        map.placed_entities.push(PlacedEntity {
            id: 900_000 + id,
            ebp_name: format!("ebps\\environment\\art_ambient\\buildings\\{stem}"),
            basis_x: [1.0, 0.0, 0.0],
            basis_y: [0.0, 1.0, 0.0],
            basis_z: [0.0, 0.0, 1.0],
            pos: [x, 0.0, 60.0],
        });
    }
    let mut w = world_on(map, Faction::Soviet, Faction::Wehrmacht);
    w.world_buildings.clear();
    w.world_buildings.push(house(1, 30.0, 60.0));
    w.world_buildings.push(house(2, 60.0, 60.0));
    assert_eq!(w.building_fire_thresholds(1), (360.0, 180.0));
    assert_eq!(w.building_fire_thresholds(2), (480.0, 120.0));
    w.heat_building(1, 361.0, None);
    assert_eq!(
        w.building_fire_stage(1),
        BuildingFireStage::Burning,
        "the church lights at 360"
    );
    w.heat_building(2, 121.0, None);
    assert_eq!(
        w.building_fire_stage(2),
        BuildingFireStage::Smoking,
        "the cottage smokes at 120"
    );
    w.heat_building(2, 300.0, None);
    assert_eq!(
        w.building_fire_stage(2),
        BuildingFireStage::Smoking,
        "and still lights at 480"
    );
    assert_eq!(w.building_damage_state(2).unwrap().smoking_damage, 120.0);
}

/// One Molotov against a house leaves it smoking and never lights it; it took 8 s to set
/// a house ablaze before. Three thrown together do light it.
#[test]
fn one_molotov_never_lights_a_house_and_three_do() {
    let src = DamageSource::labeled(0, "Conscripts", SquadRole::LineInfantry, false);
    let mut w = open_world(Faction::Soviet, Faction::Wehrmacht);
    w.world_buildings.push(house(1, 30.0, 60.0));
    w.spawn_fire_zone(
        30.0,
        54.0,
        MOLOTOV_FIRE_RADIUS,
        0,
        MOLOTOV_FIRE_TICKS,
        MOLOTOV_FIRE_DPS,
        &src,
    );
    let mut peak = 0.0f32;
    for tick in 0..(MOLOTOV_FIRE_TICKS + 8 * SIM_TICK_HZ) {
        w.step();
        let st = w.building_damage_state(1).unwrap();
        peak = peak.max(st.flame_damage);
        assert_ne!(st.fire_stage, BuildingFireStage::Burning, "tick {tick}");
        if tick < 18 * SIM_TICK_HZ {
            assert_eq!(
                st.fire_stage,
                BuildingFireStage::None,
                "no smoke after {} s",
                tick / SIM_TICK_HZ
            );
        }
    }
    let whole = MOLOTOV_FIRE_DPS * FIRE_ZONE_BUILDING_MULT * MOLOTOV_FIRE_TICKS as f32 * SIM_DT;
    assert_eq!(whole, 187.5);
    assert!(
        (peak - whole).abs() < 2.0,
        "one Molotov lays {peak} on the house, retail {whole}"
    );
    assert_eq!(w.world_buildings[0].hp, WORLD_BUILDING_HP);

    let mut w = open_world(Faction::Soviet, Faction::Wehrmacht);
    w.world_buildings.push(house(1, 30.0, 60.0));
    for dx in [-2.0f32, 0.0, 2.0] {
        w.spawn_fire_zone(
            30.0 + dx,
            54.0,
            MOLOTOV_FIRE_RADIUS,
            0,
            MOLOTOV_FIRE_TICKS,
            MOLOTOV_FIRE_DPS,
            &src,
        );
    }
    let mut lit_at = None;
    for tick in 0..MOLOTOV_FIRE_TICKS {
        w.step();
        if w.building_fire_stage(1) == BuildingFireStage::Burning {
            lit_at = Some(tick as f32 * SIM_DT);
            break;
        }
    }
    let lit_at = lit_at.expect("three Molotovs light a house");
    let want = 480.0 / (3.0 * MOLOTOV_FIRE_DPS * FIRE_ZONE_BUILDING_MULT);
    assert!(
        (lit_at - want).abs() < 1.0,
        "lit after {lit_at} s, retail {want} s"
    );
}

/// A flamethrower squad burning out a garrison heats the house at the retail rate (one 16
/// damage burst at the `ambient_building` 2.0 every cycle, about 9.6 a second): the house
/// smokes after about 19 s and lights after about 50 s, not in a few seconds.
#[test]
fn a_flamethrower_lights_a_house_in_retail_time() {
    assert!((FLAME_HOUSE_DPS - 9.6).abs() < 0.15, "{FLAME_HOUSE_DPS}");
    let mut w = open_world(Faction::Soviet, Faction::Wehrmacht);
    w.world_buildings.push(house(1, 30.0, 60.0));
    let grens = squad(&mut w, 1, SquadRole::LineInfantry, 30.0, 60.0);
    w.squads.get_mut(&grens).unwrap().garrisoned_in = Some(1);
    w.world_buildings[0].occupants = vec![grens];
    w.squads.get_mut(&grens).unwrap().hold_fire = true;
    let flamer = squad(&mut w, 0, SquadRole::Pioneer, 30.0, 50.0);
    {
        let sq = w.squads.get_mut(&flamer).unwrap();
        crate::combat::flamethrowers::carry_flamethrower(sq, "flamethrower_roks3_mp");
    }
    w.apply_commands(
        0,
        &[SimCommand::AttackSquad {
            squad_id: flamer,
            target_id: grens,
        }],
    );
    let cycle = RETAIL_FLAMETHROWER_CYCLE_SECS;
    let (mut first, mut smoked, mut lit) = (None, None, None);
    for tick in 0..(90 * SIM_TICK_HZ) {
        // The garrison is kept alive so the flamer has a minute of targets (left alone it
        // is dead in about 10 s, long before the house smokes).
        if let Some(sq) = w.squads.get_mut(&grens) {
            for hp in sq.model_hps.iter_mut() {
                *hp = 100_000.0;
            }
        }
        w.step();
        let st = w.building_damage_state(1).unwrap();
        if st.flame_damage > 0.0 && first.is_none() {
            first = Some(tick);
        }
        let Some(first) = first else { continue };
        let secs = (tick - first) as f32 * SIM_DT;
        if lit.is_none() {
            assert!(
                st.flame_damage <= FLAME_HOUSE_DPS * (secs + cycle) + 0.5,
                "{} flame damage after {secs} s: faster than the retail flamethrower",
                st.flame_damage
            );
        }
        if st.fire_stage != BuildingFireStage::None && smoked.is_none() {
            smoked = Some(secs);
        }
        if st.fire_stage == BuildingFireStage::Burning && lit.is_none() {
            lit = Some(secs);
            break;
        }
    }
    let (smoked, lit) = (
        smoked.expect("the house smokes"),
        lit.expect("the house lights"),
    );
    assert!(
        (14.0..=30.0).contains(&smoked),
        "smoking after {smoked} s (retail about 19 s)"
    );
    assert!(
        (44.0..=75.0).contains(&lit),
        "alight after {lit} s (retail about 50 s)"
    );
    // The same flame damage is what the house lost: about 480 of its 1000 hitpoints, not
    // the whole house (the flamer used to flatten it in 27 s).
    let hp = w.world_buildings[0].hp;
    assert!(
        (440.0..=560.0).contains(&hp),
        "house at {hp} of 1000 when it lights"
    );
}

/// Shells and bullets knock a house down; they never set it on fire. Renderers read the
/// two apart from `building_damage_state`.
#[test]
fn structural_damage_alone_never_lights_a_house() {
    let mut w = open_world(Faction::Soviet, Faction::Wehrmacht);
    w.world_buildings.push(house(1, 30.0, 60.0));
    w.apply_world_structure_damage(1, 900.0, None);
    for _ in 0..(20 * SIM_TICK_HZ) {
        w.step();
    }
    let st = w.building_damage_state(1).unwrap();
    assert!((st.health_frac - 0.1).abs() < 1e-3, "{}", st.health_frac);
    assert!(!st.destroyed);
    assert_eq!(
        (st.fire_stage, st.fire_heat, st.flame_damage),
        (BuildingFireStage::None, 0.0, 0.0)
    );
    assert!(w.building_fires.is_empty());
}

/// Recursively: the `damage_multiplier` of the `unit_type` row `unit` in a target table.
fn target_row_damage(v: &poz2_rgd::RgdValue, unit: &str) -> Option<f32> {
    let t = v.as_table()?;
    if t.get("unit_type")
        .and_then(poz2_rgd::RgdValue::as_str)
        .is_some_and(|u| u.eq_ignore_ascii_case(unit))
    {
        return t
            .get_path(&["weapon_multipliers", "damage_multiplier"])
            .and_then(poz2_rgd::RgdValue::as_f32);
    }
    t.entries
        .iter()
        .find_map(|e| target_row_damage(&e.value, unit))
}

/// The fire thresholds of every retail building, and the flame weapons' cycle and building
/// multipliers, read from the live archive.
#[test]
fn live_building_fire_thresholds_match_the_archive() {
    use poz2_rgd::RgdFile;
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let num = |r: &poz2_rgd::RgdTable, path: &[&str]| {
        r.get_path(path)
            .and_then(|v| v.as_f32().or_else(|| v.as_i32().map(|n| n as f32)))
    };
    let (mut buildings, mut ordinary, mut seen) = (0, 0, std::collections::BTreeSet::new());
    for e in lv.vfs.iter() {
        let p = e.vfs_path.as_str();
        if !p.starts_with("attrib/ebps/") || !p.ends_with(".rgd") {
            continue;
        }
        let Some(rgd) = lv.vfs.read(p).ok().and_then(|b| RgdFile::parse(&b).ok()) else {
            continue;
        };
        let fire = ["building_destruction_ext", "fire"];
        let (Some(ignite), Some(smoke)) = (
            num(&rgd.root, &[&fire[..], &["ignition_threshold"]].concat()),
            num(&rgd.root, &[&fire[..], &["smoking_threshold"]].concat()),
        ) else {
            continue;
        };
        buildings += 1;
        assert_eq!(retail_building_fire_thresholds(p), (ignite, smoke), "{p}");
        if (ignite, smoke)
            == (
                RETAIL_BUILDING_IGNITION_DAMAGE,
                RETAIL_BUILDING_SMOKING_DAMAGE,
            )
        {
            ordinary += 1;
        } else {
            seen.insert(poz2_map::walls::prop_stem(p));
        }
    }
    assert_eq!(buildings, 356, "retail buildings that can burn");
    assert_eq!(ordinary, 255, "of them at the ordinary 480 / 180");
    assert_eq!(
        seen.len(),
        RETAIL_BUILDING_FIRE_EXCEPTIONS.len(),
        "no stale exception rows"
    );

    // A Langres house: 1000 hitpoints, lights at 480.
    let cottage = lv
        .vfs
        .iter()
        .map(|e| e.vfs_path.clone())
        .find(|p| p.starts_with("attrib/ebps/") && p.ends_with("/log_wooden_2x2x1_cottage_01.rgd"))
        .expect("the cottage");
    let rgd = RgdFile::parse(&lv.vfs.read(&cottage).unwrap()).unwrap();
    assert_eq!(
        num(&rgd.root, &["health_ext", "hitpoints"]),
        Some(WORLD_BUILDING_HP)
    );

    for path in [
        "attrib/weapon/soviet/flame_throwers/flamethrower_roks3_mp.rgd",
        "attrib/weapon/axis/flame_throwers/pioneer_flamethrower_mp.rgd",
    ] {
        let rgd = RgdFile::parse(&lv.vfs.read(path).unwrap_or_else(|_| panic!("{path}"))).unwrap();
        let at = |rest: &[&str]| {
            num(&rgd.root, &[&["weapon_bag"][..], rest].concat())
                .unwrap_or_else(|| panic!("{path} {rest:?}"))
        };
        assert_eq!(
            at(&["damage", "max"]),
            RETAIL_FLAMETHROWER_BURST_DAMAGE,
            "{path}"
        );
        assert_eq!(
            (
                at(&["burst", "duration", "min"]),
                at(&["burst", "rate_of_fire", "max"])
            ),
            (1.0, 1.0)
        );
        assert_eq!(
            (
                at(&["cooldown", "duration", "min"]),
                at(&["cooldown", "duration", "max"])
            ),
            (1.25, 1.75)
        );
        assert_eq!(
            (
                at(&["reload", "duration", "min"]),
                at(&["reload", "duration", "max"])
            ),
            (2.0, 3.0)
        );
        assert_eq!(
            (
                at(&["reload", "frequency", "min"]),
                at(&["reload", "frequency", "max"])
            ),
            (5.0, 6.0)
        );
        assert_eq!(
            (at(&["fire", "wind_up"]), at(&["fire", "wind_down"])),
            (0.25, 0.125)
        );
        let table = rgd
            .root
            .get_path(&["weapon_bag", "target_type_table"])
            .expect("target table");
        assert_eq!(
            target_row_damage(table, "ambient_building"),
            Some(FLAME_AMBIENT_BUILDING_MULT),
            "{path}"
        );
        assert_eq!(target_row_damage(table, "building"), Some(1.25), "{path}");
    }
    let path = "attrib/weapon/soviet/explosive_weapons/grenade/molotov_cocktail_dotdamage_mp.rgd";
    let molotov = lv
        .vfs
        .iter()
        .map(|e| e.vfs_path.clone())
        .find(|p| p.ends_with("/molotov_cocktail_dotdamage_mp.rgd"))
        .unwrap_or_else(|| panic!("{path}"));
    let rgd = RgdFile::parse(&lv.vfs.read(&molotov).unwrap()).unwrap();
    let table = rgd
        .root
        .get_path(&["weapon_bag", "target_type_table"])
        .expect("target table");
    assert_eq!(
        target_row_damage(table, "building"),
        Some(FIRE_ZONE_BUILDING_MULT)
    );
    assert_eq!(
        target_row_damage(table, "ambient_building"),
        None,
        "ground fire has no ambient row"
    );
}

// =======================================================================================
// BUG-169: teams remember enemy mines
// =======================================================================================

fn mine_at(w: &mut SimWorld, owner: PlayerId, x: f32, z: f32, progress: f32) -> u32 {
    let id = 70_000 + w.field_defenses.len() as u32;
    let (team, faction) = (
        w.players[owner as usize].team,
        w.players[owner as usize].faction,
    );
    w.field_defenses.push(FieldDefense {
        id,
        owner,
        team,
        faction,
        kind: FieldDefenseKind::LandMine,
        x,
        z,
        yaw: 0.0,
        hp: 40.0,
        max_hp: 40.0,
        build_progress: progress,
        build_time_secs: 5.0,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: BunkerUpgrade::None,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    });
    id
}

fn remember(w: &mut SimWorld, team: TeamId, id: u32) {
    let d = w
        .field_defenses
        .iter()
        .find(|d| d.id == id)
        .unwrap()
        .clone();
    let mine = crate::construction::remembered_mines::RememberedMine {
        defense_id: id,
        x: d.x,
        z: d.z,
        kind: d.kind,
        trigger_radius: w.mine_trigger_radius(&d),
        seen_tick: w.tick,
        by_sweeper: false,
    };
    w.m60
        .remembered_enemy_mines
        .entry(team)
        .or_default()
        .insert(id, mine);
}

fn hold_all(w: &mut SimWorld) {
    for sq in w.squads.values_mut() {
        sq.hold_fire = true;
    }
}

/// A team that watches an enemy mine being laid keeps knowing where it is once it is
/// armed and hidden, until it goes off. A mine laid out of sight stays unknown.
#[test]
fn a_team_remembers_a_mine_it_watched_being_laid() {
    let mut w = open_world(Faction::Soviet, Faction::Wehrmacht);
    let _watchers = squad(&mut w, 1, SquadRole::LineInfantry, 0.0, 55.0);
    hold_all(&mut w);
    let seen = mine_at(&mut w, 0, 0.0, 40.0, 0.5);
    let unseen = mine_at(&mut w, 0, 100.0, -100.0, 0.5);
    w.step();
    assert!(
        w.is_point_visible_to_team(1, 0.0, 40.0) && !w.is_point_visible_to_team(1, 100.0, -100.0)
    );
    let known = w.team_remembered_mines(1);
    assert_eq!(
        known.iter().map(|m| m.defense_id).collect::<Vec<_>>(),
        vec![seen]
    );
    assert_eq!(
        (known[0].x, known[0].z, known[0].by_sweeper),
        (0.0, 40.0, false)
    );
    assert_eq!(known[0].trigger_radius, crate::construction::remembered_mines::LEGACY_MINE_TRIGGER_M);
    assert!(
        w.team_remembered_mines(0).is_empty(),
        "a team's own mines are not 'remembered enemy mines'"
    );
    assert!(w.is_mine_remembered_by_team(1, seen) && !w.is_mine_remembered_by_team(1, unseen));

    // Armed: the mine is hidden again, and still remembered.
    for d in &mut w.field_defenses {
        d.build_progress = 1.0;
    }
    for _ in 0..(10 * SIM_TICK_HZ) {
        w.step();
    }
    let d = w
        .field_defenses
        .iter()
        .find(|d| d.id == seen)
        .unwrap()
        .clone();
    assert!(
        !w.is_field_defense_visible_to_team(1, &d),
        "no sweeper: the mine itself is hidden"
    );
    assert!(!w.is_mine_sweeper_revealed([d.x, d.z], 1));
    assert!(w.is_mine_known_to_team(1, &d));
    assert!(
        w.remembered_mine_near(1, 1.5, 40.0, 0.0).is_some()
            && w.remembered_mine_near(1, 9.0, 40.0, 0.0).is_none()
    );
    assert!(
        !w.is_mine_remembered_by_team(1, unseen),
        "an armed mine nobody saw laid stays unknown"
    );
    // The observation hands the AI exactly the remembered mine.
    let obs = w.observe(1);
    assert_eq!(
        obs.m60.known_mines.iter().map(|m| m.id).collect::<Vec<_>>(),
        vec![seen]
    );
    assert!(w.observe(0).m60.known_mines.is_empty());

    // The memory is part of the lockstep state and survives a snapshot.
    let mut twin = w.clone();
    twin.m60.remembered_enemy_mines.clear();
    assert_ne!(twin.state_hash(), w.state_hash());

    w.detonate_mine(seen);
    w.step();
    assert!(
        w.team_remembered_mines(1).is_empty(),
        "a mine that went off is forgotten"
    );
}

/// A mine sweeper finds a hidden mine; the team still knows it after the sweeper walks
/// away, and forgets it once the sweeper has disarmed it.
#[test]
fn a_sweeper_finds_a_mine_and_the_team_keeps_it() {
    let mut w = open_world(Faction::Soviet, Faction::Wehrmacht);
    let mine = mine_at(&mut w, 0, 60.0, 40.0, 1.0);
    let sweeper = squad(&mut w, 1, SquadRole::Pioneer, 60.0, 48.0);
    w.squads.get_mut(&sweeper).unwrap().has_minesweeper = true;
    hold_all(&mut w);
    w.step();
    assert!(
        w.is_mine_sweeper_revealed([60.0, 40.0], 1) && !w.is_mine_sweeper_revealed([60.0, 40.0], 0)
    );
    let known = w.team_remembered_mines(1);
    assert_eq!(
        (known.len(), known[0].defense_id, known[0].by_sweeper),
        (1, mine, true)
    );

    put(&mut w, sweeper, 60.0, 100.0);
    for _ in 0..(5 * SIM_TICK_HZ) {
        w.step();
    }
    assert!(
        !w.is_mine_sweeper_revealed([60.0, 40.0], 1),
        "the sweeper has gone"
    );
    assert!(
        w.is_mine_remembered_by_team(1, mine),
        "the team still knows the mine"
    );

    put(&mut w, sweeper, 60.0, 44.5);
    for _ in 0..(6 * SIM_TICK_HZ) {
        w.step();
    }
    assert!(
        w.field_defenses.iter().all(|d| d.id != mine || d.destroyed),
        "disarmed"
    );
    assert!(
        w.team_remembered_mines(1).is_empty(),
        "a cleared mine is forgotten"
    );
}

/// Explosions clear mines without setting them off: full damage at the centre of the
/// blast, a quarter at its edge.
#[test]
fn a_blast_clears_a_mine_without_setting_it_off() {
    let mut w = open_world(Faction::Soviet, Faction::Wehrmacht);
    let near = mine_at(&mut w, 0, 0.0, 40.0, 1.0);
    let edge = mine_at(&mut w, 0, 20.0, 40.0, 1.0);
    let far = mine_at(&mut w, 0, 40.0, 40.0, 1.0);
    let bystander = squad(&mut w, 1, SquadRole::LineInfantry, 0.0, 46.0);
    let hp = w.squads[&bystander].total_hp();
    w.m60_blast_on_mines(0.5, 40.0, 3.0, 80.0);
    w.m60_blast_on_mines(22.9, 40.0, 3.0, 80.0);
    w.m60_blast_on_mines(44.0, 40.0, 3.0, 80.0);
    let state = |id| {
        w.field_defenses
            .iter()
            .find(|d| d.id == id)
            .map(|d| (d.destroyed, d.hp))
            .unwrap()
    };
    assert_eq!(
        state(near),
        (true, 0.0),
        "a shell beside the mine destroys it"
    );
    let (gone, left) = state(edge);
    assert!(
        !gone && (left - (40.0 - 80.0 * (1.0 - 0.75 * 2.9 / 3.0))).abs() < 0.05,
        "edge of the blast: {left}"
    );
    assert_eq!(state(far), (false, 40.0), "outside the blast");
    assert_eq!(
        w.squads[&bystander].total_hp(),
        hp,
        "the cleared mine did not go off"
    );
}

fn m60_think(
    w: &mut SimWorld,
    pid: PlayerId,
    st: &mut crate::ai_snares_and_mines::AiM60,
    seed: Vec<SimCommand>,
) -> Vec<SimCommand> {
    let obs = w.observe(pid);
    let mut cmds = seed;
    crate::ai_snares_and_mines::orders(st, &obs, true, &mut cmds);
    w.apply_commands(pid, &cmds);
    cmds
}

/// The AI goes round a mine it remembers and takes the point behind it.
#[test]
fn the_ai_walks_round_a_remembered_mine() {
    let (mut w, pts) = three_point_world();
    let id = squad(&mut w, 0, SquadRole::LineInfantry, -70.0, 30.0);
    let mine = mine_at(&mut w, 1, -55.0, 30.0, 1.0);
    hold_all(&mut w);
    let mut st = crate::ai_snares_and_mines::AiM60::default();
    let capture = SimCommand::Capture {
        squad_id: id,
        point_id: pts[0],
    };

    // Unknown mine: the order is left alone (the AI does not cheat).
    let cmds = m60_think(&mut w.clone(), 0, &mut st, vec![capture.clone()]);
    assert_eq!(cmds.len(), 1, "{cmds:?}");

    remember(&mut w, 0, mine);
    let danger = crate::construction::remembered_mines::LEGACY_MINE_TRIGGER_M + crate::ai_snares_and_mines::MINE_AVOID_MARGIN_M;
    let cmds = m60_think(&mut w, 0, &mut st, vec![capture.clone()]);
    let SimCommand::Move { x, z, .. } = cmds[0] else {
        panic!("a detour first: {cmds:?}")
    };
    assert!(
        dist_sq(x, z, -55.0, 30.0).sqrt() >= danger + 3.9,
        "the detour passes well clear: ({x}, {z})"
    );
    assert!(
        matches!(&cmds[1], SimCommand::Queued(c) if **c == capture),
        "then the capture: {cmds:?}"
    );

    let mut closest = f32::MAX;
    for tick in 0..(60 * SIM_TICK_HZ) {
        w.step();
        let sq = &w.squads[&id];
        closest = closest.min(dist_sq(sq.x, sq.z, -55.0, 30.0).sqrt());
        if tick % 16 == 15
            && sq.order == OrderKind::None
            && sq.target_pos.is_none()
            && sq.capturing_point.is_none()
        {
            m60_think(&mut w, 0, &mut st, vec![capture.clone()]);
        }
    }
    assert!(
        closest > danger - 0.6,
        "the squad kept {closest:.1} m from the mine"
    );
    assert!(
        w.field_defenses
            .iter()
            .any(|d| d.id == mine && !d.destroyed),
        "nobody set it off"
    );
    assert_eq!(
        w.points.iter().find(|p| p.id == pts[0]).unwrap().owner_team,
        Some(0),
        "and took the point"
    );
}

/// A mine on the point itself: with nothing to clear it the capture stands; with a mortar
/// the squad waits beside it while the mortar shells the mine from a safe distance, then
/// the mortar stops and the mine is forgotten.
#[test]
fn the_ai_shells_a_remembered_mine_from_a_safe_distance() {
    let (mut w, pts) = three_point_world();
    let id = squad(&mut w, 0, SquadRole::LineInfantry, -70.0, 30.0);
    let mine = mine_at(&mut w, 1, -40.0, 30.0, 1.0);
    remember(&mut w, 0, mine);
    hold_all(&mut w);
    let capture = SimCommand::Capture {
        squad_id: id,
        point_id: pts[0],
    };
    let mut st = crate::ai_snares_and_mines::AiM60::default();
    let cmds = m60_think(&mut w.clone(), 0, &mut st, vec![capture.clone()]);
    assert_eq!(
        cmds,
        vec![capture.clone()],
        "nothing can clear it: the point is not given up"
    );

    let mortar = squad(&mut w, 0, SquadRole::Mortar, -85.0, 30.0);
    w.squads.get_mut(&mortar).unwrap().hold_fire = true;
    let obs = w.observe(0);
    let range = obs
        .m60
        .ground_attackers
        .iter()
        .find(|g| g.0 == mortar)
        .expect("the mortar can shell ground")
        .1;
    assert!(range > 50.0, "{range}");
    let mut st = crate::ai_snares_and_mines::AiM60::default();
    let cmds = m60_think(&mut w, 0, &mut st, vec![capture.clone()]);
    assert!(
        cmds.iter().any(|c| matches!(c, SimCommand::AttackGround { squad_id, x, z } if *squad_id == mortar && (*x, *z) == (-40.0, 30.0))),
        "{cmds:?}"
    );
    assert!(
        !cmds.contains(&capture),
        "the riflemen do not walk onto the mine: {cmds:?}"
    );

    let (mut cleared_at, mut closest) = (None, f32::MAX);
    for tick in 0..(90 * SIM_TICK_HZ) {
        w.step();
        for sid in [id, mortar] {
            let sq = &w.squads[&sid];
            closest = closest.min(dist_sq(sq.x, sq.z, -40.0, 30.0).sqrt());
        }
        if tick % 8 == 7 {
            let idle = w.squads[&id].order == OrderKind::None && w.squads[&id].target_pos.is_none();
            m60_think(
                &mut w,
                0,
                &mut st,
                if idle {
                    vec![capture.clone()]
                } else {
                    Vec::new()
                },
            );
        }
        if cleared_at.is_none() && w.field_defenses.iter().all(|d| d.id != mine || d.destroyed) {
            cleared_at = Some(tick);
        }
        if cleared_at.is_some_and(|t| tick > t + 4 * SIM_TICK_HZ) {
            break;
        }
    }
    assert!(cleared_at.is_some(), "the mortar cleared the mine");
    assert!(
        closest > crate::construction::remembered_mines::LEGACY_MINE_TRIGGER_M + 2.0,
        "nobody came within {closest:.1} m of it"
    );
    assert!(w.team_remembered_mines(0).is_empty());
    assert!(
        !matches!(w.squads[&mortar].order, OrderKind::AttackGround { .. }),
        "the mortar stopped shelling"
    );
}

/// With a mine sweeper the AI sends it: the sweeper stops short of the trigger and disarms.
#[test]
fn the_ai_sends_a_sweeper_to_a_remembered_mine() {
    let mut w = open_world(Faction::Soviet, Faction::Wehrmacht);
    let mine = mine_at(&mut w, 1, 0.0, 40.0, 1.0);
    remember(&mut w, 0, mine);
    let sweeper = squad(&mut w, 0, SquadRole::Pioneer, 0.0, 0.0);
    w.squads.get_mut(&sweeper).unwrap().has_minesweeper = true;
    let mortar = squad(&mut w, 0, SquadRole::Mortar, -30.0, 0.0);
    hold_all(&mut w);
    let mut st = crate::ai_snares_and_mines::AiM60::default();
    let cmds = m60_think(&mut w, 0, &mut st, Vec::new());
    assert!(
        matches!(cmds.as_slice(), [SimCommand::Move { squad_id, x, z, .. }] if *squad_id == sweeper && dist_sq(*x, *z, 0.0, 40.0).sqrt() > 4.0),
        "the sweeper goes, the mortar is not needed: {cmds:?}"
    );
    let mut closest = f32::MAX;
    for tick in 0..(60 * SIM_TICK_HZ) {
        w.step();
        closest =
            closest.min(dist_sq(w.squads[&sweeper].x, w.squads[&sweeper].z, 0.0, 40.0).sqrt());
        if tick % 8 == 7 {
            m60_think(&mut w, 0, &mut st, Vec::new());
        }
    }
    assert!(
        w.field_defenses.iter().all(|d| d.id != mine || d.destroyed),
        "swept"
    );
    assert!(
        closest > crate::construction::remembered_mines::LEGACY_MINE_TRIGGER_M + 0.5,
        "the sweeper stayed {closest:.1} m away"
    );
    assert!(w.squads[&mortar].order == OrderKind::None);
}

// =======================================================================================
// BUG-174: the AI wires the enemy side of its sandbags
// =======================================================================================

fn sandbag_at(w: &mut SimWorld, owner: PlayerId, x: f32, z: f32, yaw: f32) -> u32 {
    let id = mine_at(w, owner, x, z, 1.0);
    let d = w.field_defenses.last_mut().unwrap();
    d.kind = FieldDefenseKind::Sandbags;
    d.yaw = yaw;
    d.hp = 220.0;
    d.max_hp = 220.0;
    id
}

/// The AI lays barbed wire on the enemy side of each of its sandbag walls, tries again
/// until the wire stands, and never with the enemy in front of the wall.
#[test]
fn the_ai_wires_the_enemy_side_of_its_sandbags() {
    let mut w = open_world(Faction::Soviet, Faction::Wehrmacht);
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    // A wall 60 m out from the HQ toward the map centre. Its yaw faces *home*, as a wall a
    // player rotated the wrong way round would: the wire still goes on the far side.
    let len = (hx * hx + hz * hz).sqrt();
    let (ux, uz) = (-hx / len, -hz / len);
    let (sx, sz) = (hx + ux * 60.0, hz + uz * 60.0);
    let home_yaw = (-ux).patan2(uz);
    let wall = sandbag_at(&mut w, 0, sx, sz, home_yaw);
    let engineers = squad(
        &mut w,
        0,
        SquadRole::Pioneer,
        sx - ux * 15.0,
        sz - uz * 15.0,
    );
    let obs = w.observe(0);
    assert_eq!(
        obs.m60.sandbags.iter().map(|s| s.id).collect::<Vec<_>>(),
        vec![wall]
    );
    assert!(obs.m60.wire_builders.contains(&engineers) && obs.m60.team_wire.is_empty());
    let side = crate::ai_snares_and_mines::sandbag_enemy_side(&obs, &obs.m60.sandbags[0]);
    assert!(
        (side.0 - ux).abs() < 1e-3 && (side.1 - uz).abs() < 1e-3,
        "the enemy side is away from home: {side:?}"
    );
    let (wx, wz) = crate::construction::wire_placement::ai_wire_spot(sx, sz, ux, uz);

    // Combat safety: with the enemy in front of the wall, nobody strings wire.
    let mut under_fire = w.clone();
    let foe = squad(
        &mut under_fire,
        1,
        SquadRole::LineInfantry,
        sx + ux * 18.0,
        sz + uz * 18.0,
    );
    hold_all(&mut under_fire);
    for _ in 0..SIM_TICK_HZ {
        under_fire.step();
    }
    assert!(
        under_fire
            .observe(0)
            .enemies
            .iter()
            .any(|e| e.squad_id == foe)
    );
    let mut st = crate::ai_snares_and_mines::AiM60::default();
    let cmds = m60_think(&mut under_fire, 0, &mut st, Vec::new());
    assert!(cmds.is_empty(), "{cmds:?}");

    // The cooldown: one order, then nothing for 20 s, then again while the wire is missing.
    let mut st = crate::ai_snares_and_mines::AiM60::default();
    let mut obs = w.observe(0);
    let order = |st: &mut crate::ai_snares_and_mines::AiM60, obs: &PlayerObservation| {
        let mut cmds = Vec::new();
        crate::ai_snares_and_mines::orders(st, obs, true, &mut cmds);
        cmds
    };
    let first = order(&mut st, &obs);
    assert!(
        matches!(first.as_slice(), [SimCommand::BuildFieldDefense { squad_id, kind: FieldDefenseKind::BarbedWire, x, z, .. }]
            if *squad_id == engineers && dist_sq(*x, *z, wx, wz) < 0.01),
        "{first:?}"
    );
    obs.tick += u64::from(SIM_TICK_HZ) * (crate::ai_snares_and_mines::WIRE_RETRY_SECS - 1);
    assert!(order(&mut st, &obs).is_empty(), "inside the cooldown");
    obs.tick += u64::from(SIM_TICK_HZ) * 2;
    assert_eq!(
        order(&mut st, &obs).len(),
        1,
        "after the cooldown, the wire still missing"
    );

    // End to end: the engineers build it.
    let mut st = crate::ai_snares_and_mines::AiM60::default();
    let mut orders = 0;
    for tick in 0..(60 * SIM_TICK_HZ) {
        if tick % 8 == 0 {
            orders += m60_think(&mut w, 0, &mut st, Vec::new()).len();
        }
        w.step();
    }
    let wire: Vec<&FieldDefense> = w
        .field_defenses
        .iter()
        .filter(|d| d.kind == FieldDefenseKind::BarbedWire && !d.destroyed)
        .collect();
    assert_eq!(
        wire.len(),
        1,
        "one run of wire for one wall ({orders} orders)"
    );
    assert!(
        wire[0].build_progress >= 0.999,
        "built: {}",
        wire[0].build_progress
    );
    assert!(
        dist_sq(wire[0].x, wire[0].z, wx, wz) < 2.0 * 2.0,
        "at the wall's enemy side: ({}, {})",
        wire[0].x,
        wire[0].z
    );
    let from_home = |x: f32, z: f32| dist_sq(x, z, hx, hz).sqrt();
    // BUG-229 (M66): tight against the wall's enemy face, 1.6 m out.
    assert!(
        from_home(wire[0].x, wire[0].z) > from_home(sx, sz) + 1.0,
        "beyond the wall, seen from home"
    );
    assert_eq!(orders, 1, "wired once, not every think");

    // Cut the wire: it is laid again.
    for d in &mut w.field_defenses {
        if d.kind == FieldDefenseKind::BarbedWire {
            d.destroyed = true;
        }
    }
    for tick in 0..(70 * SIM_TICK_HZ) {
        if tick % 8 == 0 {
            m60_think(&mut w, 0, &mut st, Vec::new());
        }
        w.step();
    }
    assert!(
        w.field_defenses
            .iter()
            .any(|d| d.kind == FieldDefenseKind::BarbedWire
                && !d.destroyed
                && d.build_progress >= 0.999),
        "re-wired after the wire was cut"
    );
}

// =======================================================================================
// BUG-175: the AI fausts tanks, in every army
// =======================================================================================

fn finished_building(w: &mut SimWorld, owner: PlayerId, kind: BuildingKind) {
    let id = w.next_building_id;
    w.next_building_id += 1;
    let (team, x, z) = (
        w.players[owner as usize].team,
        w.players[owner as usize].hq_x,
        w.players[owner as usize].hq_z + 20.0,
    );
    let max_hp = building_max_hp(kind);
    w.buildings.push(PlacedBuilding {
        id,
        owner,
        team,
        kind,
        x,
        z,
        yaw: 0.0,
        hp: max_hp,
        max_hp,
        fire_cooldown: 0.0,
        build_progress: 1.0,
        build_time_secs: 30.0,
        rally_point: None,
        production_queue: Vec::new(),
    });
}

/// Grenadiers under the AI Panzerfaust a T-70 and a T-34 that drive at them: the squad
/// closes the last metres into its 18 m range and fires, at level 10 and at level 1.
#[test]
fn ai_grenadiers_faust_an_approaching_tank() {
    for (level, t34) in [(10u8, false), (10, true), (1, false), (20, true)] {
        let mut w = open_world(Faction::Wehrmacht, Faction::Soviet);
        let grens = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
        let tank = if t34 {
            w.spawn_squad(1, SquadRole::LightTank).expect("a T-34")
        } else {
            w.spawn_blueprint(1, variant_blueprint(&w.stats, UnitVariant::T70))
                .expect("a T-70")
        };
        put(&mut w, tank, 70.0, 0.0);
        w.squads.get_mut(&tank).unwrap().hold_fire = true;
        w.apply_commands(
            1,
            &[SimCommand::Move {
                squad_id: tank,
                x: 6.0,
                z: 0.0,
                facing: None,
            }],
        );
        let mun = w.players[0].resources.munitions;
        let hp = w.squads[&tank].total_hp();
        let mut ai = crate::TacticalAiController::new_with_level(0, level);
        let mut fausted = None;
        for tick in 0..(40 * SIM_TICK_HZ) {
            if ai.thinks_at(w.tick) {
                let cmds = ai.decide(&w.observe(0));
                w.apply_commands(0, &cmds);
            }
            w.step();
            if w.squads
                .get(&grens)
                .is_some_and(|s| s.at_grenade_cooldown_ticks > 0)
            {
                fausted = Some(tick);
                break;
            }
        }
        let what = if t34 { "T-34" } else { "T-70" };
        let at = fausted
            .unwrap_or_else(|| panic!("level {level}: the Grenadiers never fausted the {what}"));
        // The Panzerfaust's 25 munitions are gone (less a few seconds of income; a high
        // level AI may have bought something else as well).
        let spent = mun - w.players[0].resources.munitions;
        assert!(spent >= 15.0, "level {level} {what}: spent {spent}");
        let gap = dist_sq(
            w.squads[&grens].x,
            w.squads[&grens].z,
            w.squads[&tank].x,
            w.squads[&tank].z,
        )
        .sqrt();
        assert!(
            gap <= 18.5,
            "level {level} {what}: fired from {gap:.1} m (range 18 m)"
        );
        // The T-70's 70 front armor never stops a Panzerfaust (160 penetration); a T-34's can.
        if !t34 {
            assert_eq!(
                w.squads[&tank].total_hp(),
                hp - 100.0,
                "level {level}: the faust's 100 damage"
            );
        }
        assert!(
            at < 30 * SIM_TICK_HZ,
            "level {level} {what}: fausted after {} s",
            at / SIM_TICK_HZ
        );
    }
}

/// Every army's mainline snare goes at a tank in range once its unlock is there:
/// Conscripts (grenade package), Grenadiers and Volksgrenadiers (nothing), Riflemen (a
/// Lieutenant or Captain) and Royal Engineers (the Platoon Command Post).
#[test]
fn every_army_snares_a_tank_in_range() {
    let armies = [
        (Faction::Soviet, SquadRole::LineInfantry),
        (Faction::Wehrmacht, SquadRole::LineInfantry),
        (Faction::Okw, SquadRole::LineInfantry),
        (Faction::UsForces, SquadRole::LineInfantry),
        (Faction::British, SquadRole::Pioneer),
    ];
    for (faction, role) in armies {
        let foe = if faction == Faction::Soviet {
            Faction::Wehrmacht
        } else {
            Faction::Soviet
        };
        let mut w = open_world(faction, foe);
        let id = squad(&mut w, 0, role, 0.0, 0.0);
        let tank = squad(&mut w, 1, SquadRole::LightTank, 12.0, 0.0);
        hold_all(&mut w);
        w.step();
        // BUG-672: Volksgrenadiers wait for a truck headquarters, as in retail.
        let needs_unlock = faction != Faction::Wehrmacht;
        if needs_unlock {
            assert!(
                w.observe(0).m60.snares.is_empty(),
                "{faction:?}: locked until its unlock"
            );
            let mut st = crate::ai_snares_and_mines::AiM60::default();
            assert!(
                m60_think(&mut w.clone(), 0, &mut st, Vec::new()).is_empty(),
                "{faction:?}"
            );
            match faction {
                Faction::Soviet => w.players[0].unlocked_at_grenade = true,
                Faction::Okw => finished_building(&mut w, 0, BuildingKind::SupportDepot),
                // The rifle AT grenade takes both officers (or a command post's research).
                Faction::UsForces => {
                    use crate::BuildingTech as T;
                    finished_building(&mut w, 0, BuildingKind::Barracks);
                    w.players[0].building_techs.extend([T::UsfActivatePlatoon, T::UsfActivateCompany]);
                }
                _ => finished_building(&mut w, 0, BuildingKind::Barracks),
            }
        }
        let obs = w.observe(0);
        let snare = obs
            .m60
            .snares
            .iter()
            .find(|s| s.0 == id)
            .unwrap_or_else(|| panic!("{faction:?}: the squad can snare"));
        let want = if faction == Faction::Wehrmacht {
            18.0
        } else {
            15.0
        };
        assert_eq!(
            (snare.1, snare.2),
            (want, 25.0),
            "{faction:?}: retail range and price"
        );
        let (mun, hp) = (w.players[0].resources.munitions, w.squads[&tank].total_hp());
        let mut st = crate::ai_snares_and_mines::AiM60::default();
        let cmds = m60_think(&mut w, 0, &mut st, Vec::new());
        assert!(
            matches!(cmds.as_slice(), [SimCommand::ThrowAtGrenade { squad_id, .. }] if *squad_id == id),
            "{faction:?}: {cmds:?}"
        );
        // BUG-244 (M66): the snare fires after its wind-up.
        w.finish_snare_windups();
        assert_eq!(
            w.players[0].resources.munitions,
            mun - 25.0,
            "{faction:?}: paid for"
        );
        assert!(
            w.squads[&id].at_grenade_cooldown_ticks > 0,
            "{faction:?}: thrown"
        );
        assert!(w.squads[&tank].total_hp() <= hp, "{faction:?}");
        // Recharging: not offered, so not ordered again.
        let mut st = crate::ai_snares_and_mines::AiM60::default();
        assert!(
            m60_think(&mut w, 0, &mut st, Vec::new()).is_empty(),
            "{faction:?}: no second throw while it recharges"
        );
    }
}

/// The squad walks into snare range of a tank a little beyond it, and leaves one far off
/// alone; a pinned squad and a broke player throw nothing.
#[test]
fn the_ai_closes_to_snare_range_and_respects_its_limits() {
    let mut w = open_world(Faction::Wehrmacht, Faction::Soviet);
    let grens = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
    let tank = squad(&mut w, 1, SquadRole::LightTank, 28.0, 0.0);
    hold_all(&mut w);
    w.step();
    let mut st = crate::ai_snares_and_mines::AiM60::default();
    let obs = w.observe(0);
    let run = |st: &mut crate::ai_snares_and_mines::AiM60, obs: &PlayerObservation, chase: bool| {
        let mut cmds = vec![SimCommand::Move {
            squad_id: grens,
            x: -50.0,
            z: 0.0,
            facing: None,
        }];
        crate::ai_snares_and_mines::orders(st, obs, chase, &mut cmds);
        cmds
    };
    let cmds = run(&mut st, &obs, true);
    assert!(
        matches!(cmds.as_slice(), [SimCommand::Move { squad_id, x, z, .. }]
            if *squad_id == grens && (dist_sq(*x, *z, 28.0, 0.0).sqrt() - 14.0).abs() < 0.1),
        "walks to 14 m from the tank instead of away: {cmds:?}"
    );
    assert_eq!(
        run(&mut st, &obs, false).len(),
        1,
        "with the chase off the squad keeps its order"
    );
    assert!(matches!(run(&mut st, &obs, false)[0], SimCommand::Move { x, .. } if x == -50.0));

    let mut far = obs.clone();
    far.enemies.iter_mut().for_each(|e| e.x = 40.0);
    assert!(
        matches!(run(&mut st, &far, true).as_slice(), [SimCommand::Move { x, .. }] if *x == -50.0),
        "40 m is not chased"
    );

    let mut near = obs.clone();
    near.enemies.iter_mut().for_each(|e| e.x = 15.0);
    assert!(
        run(&mut st, &near, true)
            .iter()
            .any(|c| matches!(c, SimCommand::ThrowAtGrenade { .. }))
    );
    let mut pinned = near.clone();
    pinned
        .own_squads
        .iter_mut()
        .for_each(|s| s.suppression = 0.8);
    assert!(
        !run(&mut st, &pinned, true)
            .iter()
            .any(|c| matches!(c, SimCommand::ThrowAtGrenade { .. })),
        "pinned"
    );

    w.players[0].resources.munitions = 20.0;
    assert!(
        w.observe(0).m60.snares.is_empty(),
        "20 munitions buy no Panzerfaust"
    );
    let _ = tank;
}

// =======================================================================================
// BUG-170: fighting distance by weapon type
// =======================================================================================

/// A burst weapon with the MP40's retail bands (near 8, mid 15, max 35).
fn give_smg(w: &mut SimWorld, id: SquadId) {
    let wp = &mut w.squads.get_mut(&id).unwrap().weapon;
    wp.rounds_per_burst = 17;
    (wp.range_near, wp.range_mid, wp.range_far) = (8.0, 15.0, 35.0);
    (wp.acc_near, wp.acc_mid, wp.acc_far) = (0.463, 0.27, 0.115);
}

/// A bolt-action rifle with the Kar98k's retail bands (near 8.75, mid 25, max 35).
fn give_rifle(w: &mut SimWorld, id: SquadId) {
    let wp = &mut w.squads.get_mut(&id).unwrap().weapon;
    wp.rounds_per_burst = 1;
    (wp.range_near, wp.range_mid, wp.range_far) = (8.75, 25.0, 35.0);
}

/// An enemy squad that stands still, holds its fire and cannot be killed.
fn dummy(w: &mut SimWorld, pid: PlayerId, x: f32, z: f32) -> SquadId {
    let id = squad(w, pid, SquadRole::LineInfantry, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.hold_fire = true;
    sq.model_hps.iter_mut().for_each(|h| *h = 1.0e6);
    id
}

fn gap(w: &SimWorld, a: SquadId, b: SquadId) -> f32 {
    dist_sq(
        w.squads[&a].x,
        w.squads[&a].z,
        w.squads[&b].x,
        w.squads[&b].z,
    )
    .sqrt()
}

/// Step until `id` has stood still for two seconds (or `secs` pass); the dummy stays whole.
fn settle(w: &mut SimWorld, id: SquadId, foe: SquadId, secs: u32) {
    let mut still = 0;
    for _ in 0..secs * SIM_TICK_HZ {
        if let Some(f) = w.squads.get_mut(&foe) {
            f.model_hps.iter_mut().for_each(|h| *h = 1.0e6);
            f.suppression = 0.0;
        }
        let at = (w.squads[&id].x, w.squads[&id].z);
        w.step();
        let moved = dist_sq(at.0, at.1, w.squads[&id].x, w.squads[&id].z).sqrt();
        still = if moved < 0.01 { still + 1 } else { 0 };
        if still >= 2 * SIM_TICK_HZ && w.squads[&id].target_pos.is_none() {
            break;
        }
    }
}

/// The classification: automatic weapons with a short mid band and flamethrowers are
/// close-range, single-shot rifles, team weapons and vehicles are not.
#[test]
fn close_range_squads_are_told_apart_by_their_weapon() {
    use crate::combat::close_quarters::{close_range_standoff, weapon_is_close_range};
    let mut w = open_world(Faction::Wehrmacht, Faction::Soviet);
    let smg = squad(&mut w, 0, SquadRole::Pioneer, 0.0, 0.0);
    give_smg(&mut w, smg);
    assert!(weapon_is_close_range(&w.squads[&smg].weapon));
    assert_eq!(
        close_range_standoff(&w.squads[&smg]),
        Some(10.0),
        "MP40: near 8 plus 2"
    );

    let rifle = squad(&mut w, 0, SquadRole::LineInfantry, 10.0, 0.0);
    give_rifle(&mut w, rifle);
    assert_eq!(close_range_standoff(&w.squads[&rifle]), None);

    // The stand-off stays inside 6-12 m whatever the near band.
    w.squads.get_mut(&smg).unwrap().weapon.range_near = 3.0;
    assert_eq!(
        close_range_standoff(&w.squads[&smg]),
        Some(6.0),
        "Sturmpionier MP44: near 3"
    );
    w.squads.get_mut(&smg).unwrap().weapon.range_near = 10.0;
    assert_eq!(
        close_range_standoff(&w.squads[&smg]),
        Some(12.0),
        "PPSh and Commando Sten: near 10"
    );
    // A light machine gun bursts too, with a long mid band.
    w.squads.get_mut(&smg).unwrap().weapon.range_mid = 25.0;
    assert_eq!(close_range_standoff(&w.squads[&smg]), None);

    // A flamethrower (range 20) is fought from 12 m.
    w.squads.get_mut(&rifle).unwrap().has_flamethrower = true;
    let d = close_range_standoff(&w.squads[&rifle]).expect("flamethrower squad");
    assert!((6.0..=12.0).contains(&d), "{d}");
    w.squads.get_mut(&rifle).unwrap().has_flamethrower = false;

    // Half the men with a submachine gun in their slots (Conscripts with PPSh).
    let models = w.squads[&rifle].models;
    let mut ppsh = w.squads[&rifle].weapon.clone();
    ppsh.rounds_per_burst = 8;
    (ppsh.range_near, ppsh.range_mid, ppsh.range_far) = (10.0, 17.0, 35.0);
    let slot = |carriers| SlotWeapon {
        upgrade: None,
        commander_upgrade: None,
        weapon: ppsh.clone(),
        carriers,
        cooldown_secs: 0.0,
        mag_remaining: 0,
        fixed: false,
        item_slots: 0,
    };
    w.squads.get_mut(&rifle).unwrap().slot_weapons = vec![slot(1)];
    assert_eq!(
        close_range_standoff(&w.squads[&rifle]),
        None,
        "one PPSh in {models} men"
    );
    w.squads.get_mut(&rifle).unwrap().slot_weapons = vec![slot(models.div_ceil(2))];
    assert_eq!(close_range_standoff(&w.squads[&rifle]), Some(12.0));

    // Machine-gun teams and vehicles keep their weapon range.
    for role in [SquadRole::MachineGun, SquadRole::LightTank] {
        let id = squad(&mut w, 1, role, 60.0, 60.0);
        give_smg(&mut w, id);
        assert_eq!(close_range_standoff(&w.squads[&id]), None, "{role:?}");
    }
}

/// On an attack-move a submachine-gun squad walks up to 6-12 m from the infantry it meets
/// (it used to stop at its 35 m far band, where an MP40 hits one shot in nine); a rifle
/// squad stops and shoots from 25-35 m.
#[test]
fn attack_moving_smg_squads_close_in_and_rifles_stand_off() {
    for close in [true, false] {
        let mut w = open_world(Faction::Wehrmacht, Faction::Soviet);
        let foe = dummy(&mut w, 1, 0.0, 0.0);
        let id = squad(&mut w, 0, SquadRole::Pioneer, -55.0, 0.0);
        if close {
            give_smg(&mut w, id)
        } else {
            give_rifle(&mut w, id)
        }
        w.apply_commands(
            0,
            &[SimCommand::AttackMove {
                squad_id: id,
                x: 40.0,
                z: 0.0,
            }],
        );
        settle(&mut w, id, foe, 60);
        let d = gap(&w, id, foe);
        if close {
            assert!(
                (5.0..=10.5).contains(&d),
                "the MP40 squad stopped {d} m from the enemy, not at 6-12 m"
            );
        } else {
            assert!(
                (25.0..=35.5).contains(&d),
                "the rifle squad stopped {d} m from the enemy, not at 25-35 m"
            );
        }
        assert!(
            matches!(w.squads[&id].order, OrderKind::AttackMove { .. }),
            "the attack-move goes on after the fight"
        );
        // The enemy gone, the attack-move walks on toward where it was sent.
        let x0 = w.squads[&id].x;
        w.squads.remove(&foe);
        for _ in 0..8 * SIM_TICK_HZ {
            w.step();
        }
        assert!(
            w.squads[&id].x > x0 + 6.0,
            "walked on from {x0} to {}",
            w.squads[&id].x
        );
    }
}

/// An attack order does the same under the Smart close-in stance (the AI's, M75 BUG-414):
/// close to the stand-off against men on foot, weapon range against a vehicle. Under the
/// retail Classic stance it stops at weapon range. Infantry off to the side of an
/// attack-move is walked at, not past.
#[test]
fn attack_orders_close_on_infantry_and_not_on_tanks() {
    for close_in in [true, false] {
        let mut w = open_world(Faction::Wehrmacht, Faction::Soviet);
        if close_in {
            w.players[0].attack_stance = crate::combat::attack_stance::AttackStance::SmartCloseIn;
        }
        let foe = dummy(&mut w, 1, 0.0, 0.0);
        let smg = squad(&mut w, 0, SquadRole::Pioneer, -34.0, 0.0);
        give_smg(&mut w, smg);
        w.step();
        let range = w.squads[&smg].vet_weapon_range_far();
        w.apply_commands(
            0,
            &[SimCommand::AttackSquad {
                squad_id: smg,
                target_id: foe,
            }],
        );
        settle(&mut w, smg, foe, 40);
        let d = gap(&w, smg, foe);
        if close_in {
            assert!((5.0..=10.5).contains(&d), "attack order: stopped at {d} m");
        } else {
            assert!(d <= range && d >= range * 0.85, "Classic: stopped at {d} m of {range}");
        }
    }

    // A tank: nothing a submachine gun gains by walking up to it.
    let mut w = open_world(Faction::Wehrmacht, Faction::Soviet);
    let tank = squad(&mut w, 1, SquadRole::LightTank, 0.0, 0.0);
    w.squads.get_mut(&tank).unwrap().hold_fire = true;
    let smg = squad(&mut w, 0, SquadRole::Pioneer, -30.0, 0.0);
    give_smg(&mut w, smg);
    w.step();
    assert_eq!(w.m60_close_quarters(&w.squads[&smg]), None);
    w.apply_commands(
        0,
        &[SimCommand::AttackMove {
            squad_id: smg,
            x: 40.0,
            z: 0.0,
        }],
    );
    for _ in 0..5 * SIM_TICK_HZ {
        w.step();
    }
    assert!(
        gap(&w, smg, tank) > 25.0,
        "held at weapon range from the tank: {}",
        gap(&w, smg, tank)
    );

    // Infantry 20 m to the side of the route: the squad turns at it.
    let mut w = open_world(Faction::Wehrmacht, Faction::Soviet);
    let foe = dummy(&mut w, 1, 0.0, 22.0);
    let smg = squad(&mut w, 0, SquadRole::Pioneer, -20.0, 0.0);
    give_smg(&mut w, smg);
    w.step();
    assert!(matches!(
        w.m60_close_quarters(&w.squads[&smg]),
        Some(crate::combat::close_quarters::CloseQuarters::Close { .. })
    ));
    w.apply_commands(
        0,
        &[SimCommand::AttackMove {
            squad_id: smg,
            x: 40.0,
            z: 0.0,
        }],
    );
    settle(&mut w, smg, foe, 40);
    let d = gap(&w, smg, foe);
    assert!((5.0..=10.5).contains(&d), "side target: stopped at {d} m");
    assert_eq!(
        w.m60_close_quarters(&w.squads[&smg]),
        Some(crate::combat::close_quarters::CloseQuarters::Hold)
    );
}

/// The AI sends its close-range squads at the infantry they fight, and pulls a rifle squad
/// back to 26 m when a submachine-gun squad gets within 12 m of it.
#[test]
fn the_ai_assaults_with_smgs_and_steps_rifles_back_from_a_rush() {
    use crate::ai_snares_and_mines::{orders, AiM60, FALL_BACK_TO_M};
    // Close-range squad, enemy infantry 18 m away.
    let mut w = open_world(Faction::Wehrmacht, Faction::Soviet);
    let pios = squad(&mut w, 0, SquadRole::Pioneer, 0.0, 0.0);
    give_smg(&mut w, pios);
    let foe = dummy(&mut w, 1, 18.0, 0.0);
    hold_all(&mut w);
    w.step();
    let obs = w.observe(0);
    assert!(
        obs.m60.close_range.contains(&(pios, 10.0)),
        "{:?}",
        obs.m60.close_range
    );
    let run = |obs: &PlayerObservation, seed: Vec<SimCommand>| {
        let mut cmds = seed;
        orders(&mut AiM60::default(), obs, true, &mut cmds);
        cmds
    };
    let to_cover = || {
        vec![SimCommand::Move {
            squad_id: pios,
            x: -12.0,
            z: 0.0,
            facing: None,
        }]
    };
    let cmds = run(&obs, to_cover());
    assert!(
        matches!(cmds.as_slice(), [SimCommand::AttackSquad { squad_id, target_id }] if *squad_id == pios && *target_id == foe),
        "{cmds:?}"
    );
    // 28 m away and no fight: the squad's own errand stands; an attack order is a fight.
    let mut far = obs.clone();
    far.enemies.iter_mut().for_each(|e| e.x = 28.0);
    assert!(matches!(
        run(&far, to_cover()).as_slice(),
        [SimCommand::Move { .. }]
    ));
    let pushed = run(
        &far,
        vec![SimCommand::AttackMove {
            squad_id: pios,
            x: 40.0,
            z: 0.0,
        }],
    );
    assert!(
        matches!(pushed.as_slice(), [SimCommand::AttackSquad { .. }]),
        "{pushed:?}"
    );
    // Already at its stand-off: it stays and shoots.
    let mut near = obs.clone();
    near.enemies.iter_mut().for_each(|e| e.x = 9.0);
    assert!(run(&near, to_cover()).is_empty());
    // Hurt, pinned or building: left alone.
    for spoil in [0, 1, 2] {
        let mut o = obs.clone();
        let s = o.own_squads.iter_mut().find(|s| s.id == pios).unwrap();
        match spoil {
            0 => s.hp_ratio = 0.3,
            1 => s.suppression = 0.8,
            _ => s.order = OrderKind::ConstructDefense(1),
        }
        assert!(
            matches!(run(&o, to_cover()).as_slice(), [SimCommand::Move { .. }]),
            "case {spoil}"
        );
    }
    // A machine-gun team is not rushed from 18 m.
    let mut mg = obs.clone();
    mg.enemies
        .iter_mut()
        .for_each(|e| e.role = SquadRole::MachineGun);
    assert!(matches!(
        run(&mg, to_cover()).as_slice(),
        [SimCommand::Move { .. }]
    ));

    // Rifles rushed by a submachine-gun squad.
    let mut w = open_world(Faction::Wehrmacht, Faction::Soviet);
    let grens = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
    give_rifle(&mut w, grens);
    let shocks = dummy(&mut w, 1, 8.0, 0.0);
    give_smg(&mut w, shocks);
    hold_all(&mut w);
    w.step();
    let obs = w.observe(0);
    assert!(!obs.m60.close_range.iter().any(|c| c.0 == grens));
    assert_eq!(obs.m60.close_range_enemies, vec![shocks]);
    let mine = obs.own_squads.iter().position(|s| s.id == grens).unwrap();
    let mut st = AiM60::default();
    let mut cmds = vec![SimCommand::AttackMove {
        squad_id: grens,
        x: 30.0,
        z: 0.0,
    }];
    orders(&mut st, &obs, true, &mut cmds);
    let [
        SimCommand::Move {
            squad_id,
            x,
            z,
            facing: Some(_),
        },
    ] = cmds.as_slice()
    else {
        panic!("{cmds:?}")
    };
    assert_eq!(*squad_id, grens);
    let from_enemy = dist_sq(*x, *z, 8.0, 0.0).sqrt();
    assert!(
        (from_enemy - FALL_BACK_TO_M).abs() < 0.5 && *x < 0.0,
        "steps back to 26 m from the rush: {from_enemy}"
    );
    // The next thinks do not turn it round again, nor repeat the order.
    let mut again = vec![SimCommand::AttackMove {
        squad_id: grens,
        x: 30.0,
        z: 0.0,
    }];
    orders(&mut st, &obs, true, &mut again);
    assert!(again.is_empty(), "{again:?}");
    // Not from enemy rifles, not out of heavy cover, not while pinned.
    let mut rifles = obs.clone();
    rifles.m60.close_range_enemies.clear();
    let mut cover = obs.clone();
    cover.own_squads[mine].cover = CoverLevel::Heavy;
    let mut pinned = obs.clone();
    pinned.own_squads[mine].suppression = 0.8;
    for (what, o) in [
        ("rifles", rifles),
        ("heavy cover", cover),
        ("pinned", pinned),
    ] {
        let mut cmds = Vec::new();
        orders(&mut AiM60::default(), &o, true, &mut cmds);
        assert!(cmds.is_empty(), "{what}: {cmds:?}");
    }

    // And in the sim: the order is carried out and the gap opens.
    let mut st = AiM60::default();
    for _ in 0..8 * SIM_TICK_HZ {
        if w.tick.is_multiple_of(4) {
            m60_think(&mut w, 0, &mut st, Vec::new());
        }
        w.step();
    }
    assert!(
        gap(&w, grens, shocks) > 20.0,
        "the rifles are {} m from the rush",
        gap(&w, grens, shocks)
    );
}

/// BUG-170 on the installed game: every army's squads sort by their retail weapon, the
/// close-range ones stop 6-12 m from infantry on an attack-move and the riflemen at 25-35 m.
#[test]
fn live_squads_fight_at_their_retail_weapon_distance() {
    use poz2_rgd::RgdFile;
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    // (army, squad, close-range, retail range/distance near and mid of its main weapon)
    let roster: &[(Faction, &str, bool, f32, f32)] = &[
        (
            Faction::Soviet,
            "combat_engineer_squad_mp",
            false,
            8.75,
            25.0,
        ),
        (Faction::Soviet, "conscript_squad_mp", false, 8.75, 25.0),
        (Faction::Soviet, "penal_battalion_mp", false, 6.0, 16.0),
        (Faction::Soviet, "shock_troops_mp", true, 10.0, 17.0),
        (Faction::Wehrmacht, "pioneer_squad_mp", true, 8.0, 15.0),
        (Faction::Wehrmacht, "grenadier_squad_mp", false, 8.75, 25.0),
        (
            Faction::Wehrmacht,
            "panzer_grenadier_squad_mp",
            true,
            5.0,
            19.0,
        ),
        (Faction::Okw, "assault_pioneer_squad_mp", true, 3.0, 15.0),
        (Faction::Okw, "volksgrenadier_squad_mp", false, 8.75, 25.0),
        (Faction::Okw, "obersoldaten_squad_mp", false, 8.75, 25.0),
        (Faction::UsForces, "rear_echelon_squad_mp", false, 4.0, 22.0),
        (Faction::UsForces, "riflemen_squad_mp", false, 6.0, 16.0),
        (Faction::UsForces, "paratrooper_squad_mp", false, 4.0, 22.0),
        (Faction::British, "sapper_squad_mp", true, 8.0, 15.0),
        (Faction::British, "tommy_squad_mp", false, 8.75, 25.0),
        (Faction::British, "commando_squad_mp", true, 10.0, 19.0),
    ];
    for &(army, stem, close, near, mid) in roster {
        let mut w = SimWorld::from_map_with_setup(
            gameplay_tests::test_map(false),
            lv.db.clone(),
            &MatchSetup {
                seed: 6170,
                players: vec![(0, army), (1, Faction::Soviet)],
            },
        );
        let foe = dummy(&mut w, 1, 0.0, 0.0);
        let id = w.spawn_blueprint(0, lv.blueprint(stem)).expect("spawned");
        put(&mut w, id, -55.0, 0.0);
        let wp = w.squads[&id].weapon.clone();
        // The archive, read directly: the bands the sim loaded and whether it bursts.
        let path = lv
            .weapons
            .get(&wp.weapon_stem.to_ascii_lowercase())
            .unwrap_or_else(|| panic!("{stem}: {}", wp.weapon_stem));
        let rgd = RgdFile::parse(&lv.vfs.read(path).expect("weapon")).expect("rgd");
        let f = |p: &[&str]| {
            rgd.root
                .get_path(p)
                .and_then(|v| v.as_f32())
                .unwrap_or_else(|| panic!("{path}: {p:?}"))
        };
        // The single-shot rifles carry `near = 0` in the archive; the loader gives those
        // its own near band, which no stand-off is derived from.
        if close {
            assert_eq!(
                f(&["weapon_bag", "range", "distance", "near"]),
                near,
                "{stem} near"
            );
            assert_eq!(wp.range_near, near, "{stem}: the sim's near band");
        }
        assert_eq!(
            f(&["weapon_bag", "range", "distance", "mid"]),
            mid,
            "{stem} mid"
        );
        assert_eq!(f(&["weapon_bag", "range", "max"]), 35.0, "{stem} max");
        assert_eq!(
            (wp.range_mid, wp.range_far),
            (mid, 35.0),
            "{stem}: the sim's copy"
        );
        let bursts = rgd
            .root
            .get_path(&["weapon_bag", "burst", "can_burst"])
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        assert_eq!(bursts, close, "{stem}: retail can_burst");
        assert_eq!(wp.rounds_per_burst > 1, close, "{stem}: the sim's burst");
        let standoff = crate::combat::close_quarters::close_range_standoff(&w.squads[&id]);
        assert_eq!(
            standoff,
            close.then(|| (near + 2.0).clamp(6.0, 12.0)),
            "{stem}"
        );

        w.apply_commands(
            0,
            &[SimCommand::AttackMove {
                squad_id: id,
                x: 40.0,
                z: 0.0,
            }],
        );
        settle(&mut w, id, foe, 60);
        let d = gap(&w, id, foe);
        match standoff {
            Some(s) => assert!(
                (5.0..=s + 0.5).contains(&d),
                "{stem} stopped {d} m from the enemy (stand-off {s})"
            ),
            None => assert!(
                (25.0..=35.5).contains(&d),
                "{stem} stopped {d} m from the enemy, not at 25-35 m"
            ),
        }
    }
}

// =======================================================================================
// BUG-222 (M66): a man snagged behind a fence rejoins his squad quickly.
// =======================================================================================

/// Ticks until soldier `man` of `id` stands within `near` m of his goal slot, and the most
/// he lagged it, stepping up to `ticks` and checking no man steps through a fence.
fn rejoin(
    w: &mut SimWorld,
    id: SquadId,
    man: usize,
    near: f32,
    ticks: usize,
) -> (Option<usize>, f32) {
    let mut worst = 0.0f32;
    let mut prev = men(w, id);
    for tick in 0..ticks {
        w.step();
        let now = men(w, id);
        for (a, b) in prev.iter().zip(now.iter()) {
            assert!(
                !w.nav.foot_step_crosses(*a, *b),
                "tick {tick}: a soldier stepped through the fence, {a:?} -> {b:?}"
            );
        }
        prev = now;
        let sq = &w.squads[&id];
        let goal = sq.slot_goal_offsets.get(man).copied().unwrap_or((0.0, 0.0));
        let at = (sq.x + sq.slot_offsets[man].0, sq.z + sq.slot_offsets[man].1);
        let lag = dist_sq(at.0, at.1, sq.x + goal.0, sq.z + goal.1).sqrt();
        worst = worst.max(lag);
        // Back with his squad: on its side of the fence (x 10) and near his slot.
        if lag <= near && at.0 > 10.3 {
            return (Some(tick), worst);
        }
    }
    (None, worst)
}

/// BUG-222: a man left on the far side of a tall fence (retail `fence_tall_01`, no vault)
/// from a squad standing just past it walks round the fence's end to his slot: he is not
/// left sliding against it.
#[test]
fn a_soldier_snagged_behind_a_fence_rejoins_quickly() {
    for moving in [false, true] {
        let (map, half) = wall_map("fence_tall_01", 10.0, 3);
        let mut w = world_on(map, Faction::Soviet, Faction::Wehrmacht);
        let id = squad(&mut w, 0, SquadRole::LineInfantry, 12.5, 0.0);
        w.step();
        if moving {
            w.apply_commands(
                0,
                &[SimCommand::Move {
                    squad_id: id,
                    x: 30.0,
                    z: 0.0,
                    facing: None,
                }],
            );
        }
        {
            // Snag man 0 behind the fence, 4.5 m behind the squad's centre.
            let sq = w.squads.get_mut(&id).unwrap();
            sq.slot_offsets[0] = (8.0 - sq.x, 0.0 - sq.z);
        }
        let (t, worst) = rejoin(&mut w, id, 0, 2.0, 40 * SIM_TICK_HZ as usize);
        // He runs round the fence's end (half length `half`) at up to 1.8x the squad's pace
        // (Milestone 85, retail's `fast`; it was 1.25x on top of the squad's own step, 2.25x
        // in all): before M66 a walking squad left him trailing up to 19.7 m for 11.5 s.
        let t = t.unwrap_or_else(|| {
            panic!(
                "moving {moving}: never rejoined (fence half {half:.1} m, worst lag {worst:.1} m)"
            )
        });
        let limit = if moving { 11 } else { 14 } * SIM_TICK_HZ as usize / 2;
        assert!(
            t <= limit,
            "moving {moving}: rejoined only after {:.1} s",
            t as f32 / SIM_TICK_HZ as f32
        );
        assert!(
            worst < 10.0,
            "moving {moving}: fell {worst:.1} m behind his slot"
        );
    }
}
