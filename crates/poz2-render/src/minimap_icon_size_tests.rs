//! #148: the player's size for the icons of the maps, read off the pixels that the match's own
//! system draws for the bezel and for the tactical map, which the second monitor shows too.

use std::f32::consts::{FRAC_PI_2, PI};

use bevy::ecs::system::RunSystemOnce;

use super::side_tests::{Drawn, draw_sized, point, pov_of};
use super::*;
use crate::input::m44_lane_b_input_tests::squad_at;
use crate::lobby::GameOptions;

fn empty_world() -> SimWorld {
    let mut w = SimWorld::from_map(crate::fog::tests::flat_map(), 7);
    w.squads.clear();
    w.points.clear();
    w.buildings.clear();
    w.tick = 1000;
    w
}

fn maps(world: &SimWorld, size: f32) -> [Drawn; 2] {
    draw_sized(world.clone(), Some(0), pov_of(0), &[], 0.0, size)
}

/// Texels within `reach` metres of `at` that `map` has otherwise than `bare`.
fn drawn_texels(map: &Drawn, bare: &Drawn, at: (f32, f32), reach: f32) -> Vec<(i32, i32)> {
    let (cx, cy) = map.layout.world_to_px(at.0, at.1);
    let (cx, cy, r) = (cx as i32, cy as i32, (reach * map.layout.scale) as i32);
    let n = map.layout.size as i32;
    let near = (-r..=r).flat_map(|dy| (-r..=r).map(move |dx| (cx + dx, cy + dy)));
    near.filter(|(x, y)| (0..n).contains(x) && (0..n).contains(y))
        .filter(|(x, y)| {
            let i = ((y * n + x) * 4) as usize;
            map.rgba[i..i + 3] != bare.rgba[i..i + 3]
        })
        .collect()
}

/// Foot, a team weapon and a tank grow and shrink with the option on both maps, and with them
/// all that is drawn about them; points and buildings are texel for texel what they were.
#[test]
fn squads_take_the_players_size_and_points_do_not() {
    let bare = maps(&empty_world(), 1.0);
    let roles = [SquadRole::LineInfantry, SquadRole::MachineGun, SquadRole::LightTank];
    let at = |i: usize| (i as f32 * 60.0 - 60.0, 0.0);
    let mut army = empty_world();
    for (i, role) in roles.into_iter().enumerate() {
        squad_at(&mut army, 0, role, at(i).0, at(i).1);
    }
    let sizes = [0.7f32, 1.0, 1.5, 2.0];
    let looks = sizes.map(|size| maps(&army, size));
    for map in 0..2 {
        for (i, role) in roles.into_iter().enumerate() {
            let areas = looks.each_ref().map(|l| drawn_texels(&l[map], &bare[map], at(i), 28.0).len() as f32);
            for (size, area) in sizes.into_iter().zip(areas) {
                let (grown, want) = (area / areas[1], size * size);
                assert!((grown / want - 1.0).abs() < 0.25, "map {map}, {role:?} at {size}: {grown} times the area");
            }
        }
    }

    let mut ground = empty_world();
    let kinds = [PointKind::Victory, PointKind::Fuel, PointKind::Munition, PointKind::Strategic];
    ground.points = (0..4).map(|i| point(i as u32, kinds[i], (i as f32 * 40.0 - 60.0, 0.0), None)).collect();
    let whole = SimWorld::from_map(crate::fog::tests::flat_map(), 7);
    ground.buildings = whole.buildings.iter().filter(|b| b.owner == 0).cloned().collect();
    let plain = maps(&ground, 1.0);
    for size in [0.7, 2.0] {
        let other = maps(&ground, size);
        for map in 0..2 {
            assert!(plain[map].rgba != bare[map].rgba, "there is something to see on map {map}");
            assert!(plain[map].rgba == other[map].rgba, "map {map} at {size}");
        }
    }
}

/// However large, no more of a squad at the edge is cut off than at its own size: its far side
/// stays where it was, and it grows into the map.
#[test]
fn a_large_icon_at_the_edge_grows_into_the_map() {
    let half = 20.0;
    for tactical in [false, true] {
        let layout = MapLayout { tactical, ..MapLayout::fit(512, 200.0, 200.0) };
        let mid = 256.0;
        let rim = if tactical { mid } else { MINIMAP_CIRCLE_R * 2.0 };
        for angle in [0.0f32, FRAC_PI_2, PI, -FRAC_PI_2] {
            let dir = (angle.cos(), angle.sin());
            for out in [0.0, 60.0, rim - 30.0, rim - 5.0, rim] {
                let at = (mid + dir.0 * out, mid + dir.1 * out);
                for size in [0.7f32, 1.0, 1.6, 2.0] {
                    let (x, y) = layout.kept_on(at, half, size);
                    let drawn = (x - mid) * dir.0 + (y - mid) * dir.1;
                    let far = drawn + half * size;
                    let what = format!("tactical {tactical}, {angle}, {out} out at {size}: {drawn}");
                    if size <= 1.0 {
                        assert!((drawn - out).abs() < 0.01, "{what}");
                    }
                    assert!(far <= rim.max(out + half) + 0.01, "{what}");
                    assert!(drawn <= out + 0.01 && out - drawn <= half + 0.01, "{what}: no further in than it grew");
                    assert!(((x - mid) * dir.1 - (y - mid) * dir.0).abs() < 0.01, "{what}: straight in");
                }
            }
        }
    }
    // On the real map: a tank at the very edge, on the side of the player's own base.
    let bare = maps(&empty_world(), 1.0);
    let mut w = empty_world();
    let edge = (0.0, w.playable_height * 0.5 - 0.5);
    squad_at(&mut w, 0, SquadRole::LightTank, edge.0, edge.1);
    let [_, small] = maps(&w, 1.0);
    let [_, large] = maps(&w, 2.0);
    let height = |map: &Drawn| {
        let rows: Vec<i32> = drawn_texels(map, &bare[1], edge, 40.0).into_iter().map(|(_, y)| y).collect();
        rows.iter().max().unwrap() - rows.iter().min().unwrap()
    };
    assert!(height(&large) as f32 > 2.0 * height(&small) as f32, "{} and {}", height(&small), height(&large));
}

/// A click takes the squad whose icon it is on, and a building only from as near as before.
#[test]
fn a_click_reaches_as_far_as_the_icon_is_large() {
    let mut images = Assets::<Image>::default();
    let map = SimWorld::from_map(crate::fog::tests::flat_map(), 7).map().clone();
    let mut state = init_minimap_state(&map, None, 512, &mut images);
    let [small, plain, large] = [0.7, 1.0, 2.0].map(|size| {
        state.icon_size = size;
        let ptr = state.tactical_pointer(0.5, 0.5);
        (ptr.squad_reach, ptr.reach)
    });
    assert_eq!(plain.0, plain.1);
    assert!((large.0 / plain.0 - 2.0).abs() < 1e-3 && (small.0 / plain.0 - 0.7).abs() < 1e-3);
    assert_eq!([small.1, large.1], [plain.1; 2]);

    // What is drawn at the corner of a large plate is the squad to a click.
    let mut w = empty_world();
    let id = squad_at(&mut w, 0, SquadRole::LineInfantry, 10.0, 10.0);
    let at = (10.0 + 1.5 * plain.0, 10.0);
    let click = |reaches| {
        let mut ctrl = PlayerControlState::default();
        crate::tactical_map_orders::click_select(&w, 0, &mut ctrl, at, reaches, false, 0.0);
        ctrl.selected.contains(&id)
    };
    assert_eq!([click(plain), click(large)], [false, true]);
}

/// The option is taken over with the next frame, not with the next of the picture's redraws,
/// and both maps show it: the second monitor's window hangs the same picture as the overlay.
#[test]
fn the_maps_follow_the_option_at_once() {
    let mut w = empty_world();
    squad_at(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
    let mut images = Assets::<Image>::default();
    let state = init_minimap_state(w.map(), None, 512, &mut images);
    let mut ecs = World::new();
    ecs.insert_resource(Time::<()>::default());
    ecs.insert_resource(crate::m21_render_clarity_tests::sim_with(w, pov_of(0)));
    // Only the second monitor's map is open.
    ecs.insert_resource(PlayerControlState::default());
    let mut second = SecondMap::default();
    second.live = true;
    ecs.insert_resource(second);
    ecs.insert_resource(state);
    ecs.insert_resource(images);
    ecs.insert_resource(GameOptions::default());
    let frames = |ecs: &mut World| {
        ecs.run_system_once(update_minimap_texture).unwrap();
        let mm = ecs.resource::<MinimapState>();
        [mm.minimap.last_frame.clone(), mm.tactical.last_frame.clone()]
    };
    let before = frames(&mut ecs);
    assert!(frames(&mut ecs) == before, "nothing has changed");
    ecs.resource_mut::<GameOptions>().minimap_icon_size = 1.5;
    let after = frames(&mut ecs);
    assert!(after[0] != before[0] && after[1] != before[1]);
    ecs.resource_mut::<GameOptions>().minimap_icon_size = 1.0;
    assert!(frames(&mut ecs) == before, "and back");
}
