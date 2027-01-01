//! Issue #162: tall walls, fences and other shot-blocking cover stop direct fire; low cover
//! does not.
use crate::combat::shot_blockers::ShotBlocker;
use crate::combat::veterancy_and_ballistics_tests::live;
use crate::cover::wall_hopping_and_mines_tests::{men, wall_map, world_on};
use crate::vehicles::bulletins_and_crush_tests::{clear_field, field};
use crate::*;
use poz2_rgd::{RgdTable, RgdValue};
use std::collections::BTreeMap;

const SEC: usize = SIM_TICK_HZ as usize;
/// Where the wall of the offline fixture stands: along z, at this x.
const WALL_X: f32 = 10.0;

/// What `is_shot_blocking` makes of a blueprint: `(half x, half z, offset x, offset z)`.
fn shot_box(root: &RgdTable) -> Option<[f32; 4]> {
    let flag = |p: &[&str]| root.get_path(p).and_then(RgdValue::as_bool) == Some(true);
    if !flag(&["line_of_sight_ext", "is_shot_blocking"]) || !flag(&["impass_ext", "land"]) {
        return None;
    }
    let num = |a: &str, b: &str| {
        let v = root.get_path(&["entity_blueprint_ext", "simbox", a, b]);
        (v.and_then(RgdValue::as_f32).unwrap_or(0.0) * 1000.0).round() / 1000.0 + 0.0
    };
    let b = [
        num("scale", "x"),
        num("scale", "z"),
        num("offset", "x"),
        num("offset", "z"),
    ];
    (b[0] > 0.0 && b[1] > 0.0).then_some(b)
}

/// The table against the installed game: every environment and gameplay blueprint that stops
/// shots is in it, in the solid table, a house or a hedgerow, and nothing else is.
#[test]
fn live_shot_blocker_table_matches_the_archive() {
    let Some(l) = live() else { return };
    let mut want = BTreeMap::new();
    let mut vaultable = Vec::new();
    for e in l.vfs.iter() {
        let p = e.vfs_path.as_str();
        if !p.ends_with(".rgd")
            || !(p.starts_with("attrib/ebps/environment/")
                || p.starts_with("attrib/ebps/gameplay/"))
        {
            continue;
        }
        let stem = poz2_map::walls::prop_stem(p);
        let root = l.rgd(p).root;
        let Some(row) = shot_box(&root) else {
            continue;
        };
        if root.get("vaultable_ext").is_some() {
            vaultable.push(stem.clone());
        }
        if let Some(solid) = poz2_map::standing_solid_prop(&stem) {
            assert!(solid.shot_blocking, "{stem}");
            continue;
        }
        if root.get_path(&["hold_ext", "num_slots"]).is_some()
            || poz2_map::is_heavy_hedgerow(&stem)
        {
            continue;
        }
        want.insert(stem, row);
    }
    if std::env::var_os("SHOT_BLOCKER_TABLE").is_some() {
        for (stem, [hx, hz, ox, oz]) in &want {
            println!("    (\"{stem}\", {hx:?}, {hz:?}, {ox:?}, {oz:?}),");
        }
    }
    assert!(vaultable.is_empty(), "men shoot over these: {vaultable:?}");
    let have: BTreeMap<String, [f32; 4]> = poz2_map::RETAIL_SHOT_BLOCKERS
        .iter()
        .map(|r| (r.0.to_string(), [r.1, r.2, r.3, r.4]))
        .collect();
    assert_eq!(
        have.keys().collect::<Vec<_>>(),
        want.keys().collect::<Vec<_>>()
    );
    for (stem, row) in &want {
        let near = have[stem].iter().zip(row).all(|(a, b)| (a - b).abs() < 1e-3);
        assert!(near, "{stem}: {:?} vs {row:?}", have[stem]);
    }
}

// ---- the line and the box -------------------------------------------------------------------

/// A wall 4 m long and 40 cm thick along x at the origin, turned by `yaw`.
fn slab(yaw: f32, closed: bool) -> ShotBlocker {
    use poz2_map::portable_math::PortableMath;
    ShotBlocker {
        entity_id: 1,
        x: 0.0,
        z: 0.0,
        tangent_x: yaw.pcos(),
        tangent_z: yaw.psin(),
        half_len: 2.0,
        half_depth: 0.2,
        closed,
    }
}

/// Nobody shoots through a wall he leans on, however deep his squad's middle is in it, and he
/// still shoots along it and away from it.
#[test]
fn a_squad_leaning_into_a_wall_is_still_on_its_own_side() {
    use poz2_map::portable_math::PortableMath;
    for step in 0..12 {
        let yaw = step as f32 * std::f32::consts::PI / 6.0;
        let wall = slab(yaw, true);
        let crosses = |a: (f32, f32), b: (f32, f32)| {
            let w = |(u, v): (f32, f32)| {
                (
                    u * yaw.pcos() - v * yaw.psin(),
                    u * yaw.psin() + v * yaw.pcos(),
                )
            };
            let (a, b) = (w(a), w(b));
            let hit = wall.crosses(a.0, a.1, b.0, b.1);
            assert_eq!(hit, wall.crosses(b.0, b.1, a.0, a.1), "both ways alike");
            hit
        };
        for near in [0.05, 0.1, 0.19, 0.3, 1.45, 6.0] {
            for far in [0.05, 0.1, 0.19, 0.3, 1.45, 20.0] {
                for along in [-1.5, 0.0, 1.5] {
                    assert!(
                        crosses((0.0, near), (along, -far)),
                        "yaw {yaw}: through the wall from {near} to {along}, -{far}"
                    );
                }
            }
            // Straight out, and out at an angle.
            assert!(!crosses((0.0, near), (0.0, 20.0)), "yaw {yaw}: from {near}");
            assert!(!crosses((0.0, near), (15.0, 9.0)), "yaw {yaw}: from {near}");
        }
        // Two squads on the same side, both with their backs in it.
        assert!(!crosses((-1.0, 0.1), (1.0, 0.1)));
        // Round the end.
        assert!(!crosses((3.0, 5.0), (3.0, -5.0)));
    }
}

/// A bush is walked into: whoever stands in it shoots out of it on every side.
#[test]
fn a_man_in_a_bush_shoots_out_of_it() {
    let bush = slab(0.0, false);
    assert!(!bush.crosses(0.0, 0.1, 0.0, -20.0));
    assert!(bush.crosses(0.0, 5.0, 0.0, -20.0));
}

// ---- a wall between two squads --------------------------------------------------------------

/// A wall of `stem` pieces with a Conscript squad at `ours` and a Grenadier squad at `theirs`
/// (metres from the wall), each of which the other side sees.
fn across_the_wall(stem: &str, ours: f32, theirs: f32) -> (SimWorld, SquadId, SquadId) {
    let (map, _) = wall_map(stem, WALL_X, 13);
    let mut w = world_on(map, Faction::Soviet, Faction::Wehrmacht);
    let a = field(&mut w, 0, "conscript_squad_mp", WALL_X - ours, 0.0);
    let b = field(&mut w, 1, "grenadier_squad_mp", WALL_X + theirs, 0.0);
    clear_field(&mut w, &[a, b]);
    lit(&mut w, WALL_X, 0.0);
    w.refresh_shot_block_cache();
    (w, a, b)
}

/// Both sides see everything round `(x, z)`, over any wall.
fn lit(w: &mut SimWorld, x: f32, z: f32) {
    w.recon_reveals = (0..2)
        .map(|team| ReconReveal {
            team,
            x,
            z,
            radius: 60.0,
            remaining_secs: 1.0e6,
        })
        .collect();
}

fn health(w: &SimWorld, id: SquadId) -> f32 {
    w.squads
        .get(&id)
        .map_or(0.0, |s| s.model_hps.iter().sum::<f32>())
}

/// Let the two squads stand and shoot for `secs`. The health both lost.
fn firefight(w: &mut SimWorld, ids: [SquadId; 2], secs: usize) -> f32 {
    let before: f32 = ids.iter().map(|&id| health(w, id)).sum();
    for _ in 0..secs * SEC {
        w.step();
    }
    before - ids.iter().map(|&id| health(w, id)).sum::<f32>()
}

/// Squads either side of a tall wall never hurt each other, near it or far; the wall gone,
/// they do.
#[test]
fn nobody_shoots_through_a_tall_wall_until_it_is_down() {
    for stem in [
        "concrete_l_04",
        "concrete_m_01",
        "fence_tall_01",
        "fence_tall_02",
        "fence_wall_01",
        "brickwall_l_01",
    ] {
        for (ours, theirs) in [(1.5, 1.5), (1.5, 14.0), (12.0, 12.0)] {
            let (mut w, a, b) = across_the_wall(stem, ours, theirs);
            assert!(w.is_squad_visible_to_team(b, 0) && w.is_squad_visible_to_team(a, 1));
            let blocked = |w: &SimWorld| {
                let (sa, sb) = (&w.squads[&a], &w.squads[&b]);
                (
                    w.direct_fire_blocked_at(sa, sb),
                    w.direct_fire_blocked_at(sb, sa),
                )
            };
            assert_eq!(blocked(&w), (true, true), "{stem} at {ours}/{theirs}");
            let lost = firefight(&mut w, [a, b], 8);
            assert_eq!(lost, 0.0, "{stem} at {ours}/{theirs}: shot through");
            assert_eq!(blocked(&w), (true, true), "{stem} at {ours}/{theirs}");
            // Every piece blown down.
            let half = w.map.placed_entities.iter().map(|e| e.pos[2]).fold(0.0, f32::max);
            let mut z = -half;
            while z <= half {
                w.map_mut()
                    .cover
                    .objects
                    .iter_mut()
                    .for_each(|o| o.hp = o.hp.min(1.0));
                w.terrain_blast(
                    WALL_X,
                    z,
                    3.0,
                    2000.0,
                    battlefield_terrain::TerrainBlastKind::Explosive,
                    None,
                );
                z += 1.0;
            }
            assert_eq!(blocked(&w), (false, false), "{stem}: the same tick");
            assert!(w.shot_blockers().is_empty(), "{stem} still stands");
            let lost = firefight(&mut w, [a, b], 12);
            assert!(lost > 0.0, "{stem} at {ours}/{theirs}: a clear line, no shot");
        }
    }
}

/// A tank that drives a tall wall flat opens the line of fire with it.
#[test]
fn a_crushed_wall_piece_opens_the_line_of_fire() {
    for stem in ["fence_tall_01", "concrete_l_04"] {
        let (mut w, a, b) = across_the_wall(stem, 8.0, 8.0);
        let blocked = |w: &SimWorld| {
            w.shot_blocker_between(w.squads[&a].x, 0.0, w.squads[&b].x, 0.0)
        };
        assert!(blocked(&w));
        let gone = w.crush_props_under(WALL_X, 0.0, poz2_map::CrushTier::Medium);
        assert!(!gone.is_empty(), "{stem} stood the tank");
        assert!(!blocked(&w), "{stem}: the same tick");
        w.refresh_shot_block_cache();
        assert!(!blocked(&w), "{stem}: and after the cache is rebuilt");
        assert!(
            w.shot_blocker_between(WALL_X - 8.0, 20.0, WALL_X + 8.0, 20.0),
            "{stem}: the rest stands"
        );
    }
}

/// Low cover is shot over, as retail has it.
#[test]
fn low_walls_are_shot_over() {
    for stem in [
        "sandbag_wall_01",
        "low_brick_wall_01",
        "stone_low_rough",
        "rough_m_01",
        "fence_long_01",
        "concrete_m_04",
    ] {
        let (mut w, a, b) = across_the_wall(stem, 2.0, 12.0);
        assert!(w.shot_blockers().is_empty(), "{stem}");
        let sq = &w.squads[&a];
        assert!(!w.hedgerow_blocks_direct_fire(sq, w.squads[&b].x, 0.0), "{stem}");
        assert!(firefight(&mut w, [a, b], 12) > 0.0, "{stem} stopped the fire");
    }
}

/// The PaK 43 shoots through the wall and a mortar over it; everybody else is stopped, the
/// machine guns of a tank included.
#[test]
fn a_tall_wall_stops_every_flat_gun_but_the_pak43() {
    let (mut w, _, b) = across_the_wall("concrete_l_04", 8.0, 8.0);
    let (tx, tz) = (w.squads[&b].x, w.squads[&b].z);
    for (stem, stopped) in [
        ("conscript_squad_mp", true),
        ("m1910_maxim_heavy_machine_gun_squad_mp", true),
        ("t_34_76_squad_mp", true),
        ("pm-82_41_mortar_squad_mp", false),
    ] {
        let id = field(&mut w, 0, stem, WALL_X - 15.0, 0.0);
        let sq = &w.squads[&id];
        assert_eq!(w.hedgerow_blocks_direct_fire(sq, tx, tz), stopped, "{stem}");
        w.squads.remove(&id);
    }
    let id = field(&mut w, 0, "conscript_squad_mp", WALL_X - 15.0, 0.0);
    w.squads.get_mut(&id).unwrap().weapon.weapon_stem = "pak43_88mm_atg_mp".into();
    assert!(!w.hedgerow_blocks_direct_fire(&w.squads[&id], tx, tz), "PaK 43");
}

/// A mortar crew's rifles stop at the wall their shells fly over.
#[test]
fn the_rifles_of_a_mortar_crew_do_not_shoot_through_a_wall() {
    let crew_fire = |stem: &str| {
        let (map, _) = wall_map(stem, WALL_X, 13);
        let mut w = world_on(map, Faction::Soviet, Faction::Wehrmacht);
        let tube = field(&mut w, 0, "pm-82_41_mortar_squad_mp", WALL_X - 9.0, 0.0);
        let men = field(&mut w, 1, "grenadier_squad_mp", WALL_X + 9.0, 0.0);
        clear_field(&mut w, &[tube, men]);
        lit(&mut w, WALL_X, 0.0);
        let sq = w.squads.get_mut(&tube).unwrap();
        sq.setup_progress = 1.0;
        sq.facing_yaw = std::f32::consts::FRAC_PI_2;
        // The tube itself is silent.
        sq.shot_cooldown = 1.0e6;
        w.squads.get_mut(&men).unwrap().hold_fire = true;
        let before = health(&w, men);
        for _ in 0..10 * SEC {
            w.step();
        }
        before - health(&w, men)
    };
    assert!(crew_fire("sandbag_wall_01") > 0.0, "over a low wall");
    assert_eq!(crew_fire("concrete_l_04"), 0.0, "through a tall one");
}

/// The coaxial and hull machine guns asked for hedgerows only and fired through walls.
#[test]
fn the_machine_guns_of_a_tank_do_not_shoot_through_a_wall() {
    let duel = |stem: &str| {
        let (map, _) = wall_map(stem, WALL_X, 13);
        let mut w = world_on(map, Faction::Soviet, Faction::Wehrmacht);
        let tank = field(&mut w, 0, "t_34_76_squad_mp", WALL_X - 9.0, 0.0);
        let b = field(&mut w, 1, "grenadier_squad_mp", WALL_X + 9.0, 0.0);
        clear_field(&mut w, &[tank, b]);
        lit(&mut w, WALL_X, 0.0);
        let sq = w.squads.get_mut(&tank).unwrap();
        sq.facing_yaw = std::f32::consts::FRAC_PI_2;
        sq.turret_yaw = std::f32::consts::FRAC_PI_2;
        let before = health(&w, b);
        for _ in 0..8 * SEC {
            w.step();
        }
        before - health(&w, b)
    };
    assert_eq!(duel("concrete_l_04"), 0.0, "through the wall");
    assert!(duel("sandbag_wall_01") > 0.0, "over the sandbags");
}

/// A squad's middle can end up on the wall's own line, or a hand's breadth past it, with all
/// its men along one side: it is on their side, as shooter and as target.
#[test]
fn a_squad_is_on_the_side_of_the_wall_its_men_are_on() {
    for off in [-0.12, -0.0, 0.0, 0.12] {
        let (mut w, a, b) = across_the_wall("concrete_l_04", 0.0, 12.0);
        let near = field(&mut w, 1, "grenadier_squad_mp", WALL_X - 12.0, 0.0);
        let sq = w.squads.get_mut(&a).unwrap();
        sq.x = WALL_X + off;
        for (i, o) in sq.slot_offsets.iter_mut().enumerate() {
            *o = (-1.4 - off, i as f32 * 1.5 - 3.0);
        }
        let (sq, far, near) = (&w.squads[&a], &w.squads[&b], &w.squads[&near]);
        assert!(w.direct_fire_blocked_at(sq, far), "{off}: through the wall");
        assert!(w.direct_fire_blocked_at(far, sq), "{off}: through the wall at it");
        assert!(w.direct_fire_line_blocked(far.x, far.z, sq), "{off}");
        assert!(!w.direct_fire_blocked_at(sq, near), "{off}: its own side");
        assert!(!w.direct_fire_blocked_at(near, sq), "{off}: from its own side");
    }
}

// ---- Port of Hamburg ------------------------------------------------------------------------

fn hamburg(l: &crate::combat::veterancy_and_ballistics_tests::Live, name: &str) -> SimWorld {
    let map = ScenarioMap::load_from_vfs(&l.vfs, &format!("{name}.sgb")).expect(name);
    let setup = MatchSetup {
        seed: 162,
        players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
    };
    let mut w = SimWorld::from_map_with_setup(map, l.db.clone(), &setup);
    w.refresh_shot_block_cache();
    w
}

/// The reported map, both sizes: across every metre of every tall concrete wall, leaning on it
/// or standing back, joints between its pieces included, no rifle has a line.
#[test]
fn live_hamburg_tall_walls_have_no_gap() {
    let Some(l) = live() else { return };
    for name in ["6p_port_of_hamburg", "8p_port_of_hamburg"] {
        let w = hamburg(&l, name);
        let stems: BTreeMap<u32, String> = w
            .map
            .placed_entities
            .iter()
            .map(|e| (e.id, poz2_map::walls::prop_stem(&e.ebp_name)))
            .collect();
        let blockers = w.shot_blockers();
        let count = |stem: &str| {
            blockers
                .iter()
                .filter(|b| stems[&b.entity_id] == stem)
                .count()
        };
        for (stem, want) in [
            ("concrete_l_04", 197),
            ("brickwall_l_01", 17),
            ("brick_rubble_wall_piece_01", 10),
            ("brick_rubble_wall_piece_03", 13),
            ("building_ruinedwall_01", 4),
            ("building_wall_01", 20),
            // Low cover and what retail shoots past.
            ("sandbag_wall_02", 0),
            ("concrete_m_03", 0),
            ("concrete_m_04", 0),
        ] {
            assert_eq!(count(stem), want, "{name}: {stem}");
        }
        for b in blockers.iter().filter(|b| stems[&b.entity_id] == "concrete_l_04") {
            let at = |a: f32, c: f32| {
                (
                    b.x + b.tangent_x * a - b.tangent_z * c,
                    b.z + b.tangent_z * a + b.tangent_x * c,
                )
            };
            for i in -20..=20 {
                // The blocker reaches past the piece's own end, over the joint.
                let a = i as f32 / 20.0 * (b.half_len - 0.02);
                for (near, far) in [(0.05, 0.05), (0.1, 12.0), (1.43, 1.43), (1.43, 20.0)] {
                    let (p, q) = (at(a, near), at(a, -far));
                    assert!(
                        w.shot_blocker_between(p.0, p.1, q.0, q.1)
                            && w.shot_blocker_between(q.0, q.1, p.0, p.1),
                        "{name}: piece {} at {a:.2}, {near} to -{far}",
                        b.entity_id
                    );
                }
            }
        }
    }
}

/// The report itself: a squad sent to the middle of a tall wall takes cover on one side of it,
/// and neither it nor the squad across can shoot until the wall is blown open.
#[test]
fn live_hamburg_squads_across_a_wall_wait_for_a_breach() {
    let Some(l) = live() else { return };
    let mut w = hamburg(&l, "6p_port_of_hamburg");
    let wall_ids: std::collections::BTreeSet<u32> = w
        .map
        .placed_entities
        .iter()
        .filter(|e| poz2_map::walls::prop_stem(&e.ebp_name) == "concrete_l_04")
        .map(|e| e.id)
        .collect();
    let walls: Vec<ShotBlocker> = w
        .shot_blockers()
        .into_iter()
        .filter(|b| wall_ids.contains(&b.entity_id))
        .collect();
    let world = |b: &ShotBlocker, a: f32, c: f32| {
        (
            b.x + b.tangent_x * a - b.tangent_z * c,
            b.z + b.tangent_z * a + b.tangent_x * c,
        )
    };
    let across = |b: &ShotBlocker, x: f32, z: f32| {
        -(x - b.x) * b.tangent_z + (z - b.z) * b.tangent_x
    };
    // Pieces with nothing but themselves between two squads 10 m either side.
    let clear = |w: &SimWorld, b: &ShotBlocker| {
        let (p, q) = (world(b, 0.0, 10.0), world(b, 0.0, -10.0));
        let (hw, hh) = (w.playable_width * 0.5, w.playable_height * 0.5);
        let open = |(x, z): (f32, f32)| {
            x.abs() < hw - 10.0
                && z.abs() < hh - 10.0
                && !w.nav.is_blocked_world_for(x, z, NavAgent::Infantry)
        };
        open(p)
            && open(q)
            && open(world(b, 0.0, 1.6))
            && open(world(b, 0.0, -1.6))
            && !w.world_buildings.iter().any(|h| dist_sq(h.x, h.z, b.x, b.z) < 22.0 * 22.0)
            && w.shot_blockers()
                .iter()
                .filter(|o| o.crosses(p.0, p.1, q.0, q.1))
                .count()
                == 1
    };
    // Not next to each other: the breach in one is a gap in its neighbour.
    let mut spots: Vec<ShotBlocker> = Vec::new();
    for b in walls.iter().filter(|b| clear(&w, b)) {
        if spots.len() < 4 && spots.iter().all(|s| dist_sq(s.x, s.z, b.x, b.z) > 30.0 * 30.0) {
            spots.push(*b);
        }
    }
    assert!(spots.len() >= 2, "walls with open ground on both sides");
    for b in spots {
        let (p, q) = (world(&b, 0.0, 6.0), world(&b, 0.0, -10.0));
        let ours = field(&mut w, 0, "conscript_squad_mp", p.0, p.1);
        let theirs = field(&mut w, 1, "grenadier_squad_mp", q.0, q.1);
        clear_field(&mut w, &[ours, theirs]);
        lit(&mut w, b.x, b.z);
        // Click the wall itself.
        w.apply_commands(
            0,
            &[SimCommand::Move {
                squad_id: ours,
                x: b.x,
                z: b.z,
                facing: None,
            }],
        );
        let lost = firefight(&mut w, [ours, theirs], 10);
        let sq = &w.squads[&ours];
        let side = across(&b, sq.x, sq.z);
        println!(
            "piece {}: the squad's middle is {side:.2} m from the wall, its men {:?}",
            b.entity_id,
            men(&w, ours)
                .iter()
                .map(|m| across(&b, m.0, m.1))
                .collect::<Vec<_>>()
        );
        assert!(side > 0.0, "piece {}: went through the wall", b.entity_id);
        assert_eq!(lost, 0.0, "piece {}: shot through the wall", b.entity_id);
        let t = &w.squads[&theirs];
        assert!(w.direct_fire_blocked_at(sq, t));
        assert!(w.direct_fire_blocked_at(t, sq));
        // A charge at the foot of the wall.
        w.terrain_blast(
            b.x,
            b.z,
            4.0,
            1000.0,
            battlefield_terrain::TerrainBlastKind::Demolition,
            None,
        );
        assert!(w.destroyed_props.contains(&b.entity_id));
        let (sq, t) = (&w.squads[&ours], &w.squads[&theirs]);
        assert!(
            !w.direct_fire_blocked_at(sq, t),
            "piece {}: the breach is open",
            b.entity_id
        );
        assert!(
            firefight(&mut w, [ours, theirs], 12) > 0.0,
            "piece {}: a breach, and no shot",
            b.entity_id
        );
    }
}

/// The cache answers as a fresh list does, the tick something falls included, and a garrison
/// shoots out of a house that has a ruin built into it.
#[test]
fn live_hamburg_cache_and_garrisons() {
    let Some(l) = live() else { return };
    let mut w = hamburg(&l, "8p_port_of_hamburg");
    let houses: Vec<(f32, f32)> = w.world_buildings.iter().map(|h| (h.x, h.z)).collect();
    let all = w.shot_blockers();
    let holding = |b: &&ShotBlocker| {
        let mut open = **b;
        open.closed = true;
        houses.iter().any(|&(x, z)| open.crosses(x, z, x, z) || {
            let (dx, dz) = (x - b.x, z - b.z);
            (dx * b.tangent_x + dz * b.tangent_z).abs() <= b.half_len
                && (dz * b.tangent_x - dx * b.tangent_z).abs() <= b.half_depth
        })
    };
    let built_in: Vec<&ShotBlocker> = all.iter().filter(holding).collect();
    assert!(!built_in.is_empty(), "no ruin stands in a house any more");
    assert!(built_in.iter().all(|b| !b.closed));
    let felled: Vec<u32> = all.iter().step_by(3).map(|b| b.entity_id).collect();
    w.destroyed_props.extend(felled);
    let fresh: Vec<ShotBlocker> = {
        let mut copy = w.clone();
        copy.refresh_shot_block_cache();
        copy.shot_blockers()
    };
    assert!(fresh.len() < all.len());
    let mut hits = 0;
    for (i, b) in all.iter().enumerate() {
        let (dx, dz) = ((i % 7) as f32 * 4.0 - 12.0, (i % 5) as f32 * 5.0 - 10.0);
        let (p, q) = ((b.x - dx, b.z - dz), (b.x + dx, b.z + dz));
        let want = fresh.iter().any(|f| f.crosses(p.0, p.1, q.0, q.1));
        assert_eq!(w.shot_blocker_between(p.0, p.1, q.0, q.1), want);
        hits += usize::from(want);
    }
    assert!(hits > 0 && hits < all.len());
}
