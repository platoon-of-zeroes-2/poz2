//! What stands on the maps, read off the pixels that the match's own system draws for the bezel
//! and for the tactical map: bases without clutter, squads by what they are and what they do.

use super::side_tests::{Drawn, draw, pov_of};
use super::*;
use crate::input::m44_lane_b_input_tests::squad_at;

fn empty_world() -> SimWorld {
    let mut w = SimWorld::from_map(crate::fog::tests::flat_map(), 7);
    w.squads.clear();
    w.points.clear();
    w.tick = 1000;
    w
}

/// The texels within `reach` metres of `at`.
fn around(map: &Drawn, at: (f32, f32), reach: f32) -> Vec<[u8; 3]> {
    let r = (reach * map.layout.scale) as i32;
    let step = 1.0 / map.layout.scale;
    let spot = |dx: i32, dy: i32| map.at((at.0 + dx as f32 * step, at.1 + dy as f32 * step));
    (-r..=r).flat_map(|dy| (-r..=r).map(move |dx| (dx, dy))).map(|(dx, dy)| spot(dx, dy)).collect()
}

fn plain(map: &Drawn, at: (f32, f32), reach: f32) -> bool {
    let ground = map.at((0.0, 100.0));
    around(map, at, reach).iter().all(|rgb| *rgb == ground)
}

/// A base is its HQ on the corner minimap, and what can be clicked in it on the tactical map.
/// Nobody's bunkers are on either, whoever looks.
#[test]
fn a_base_is_not_cluttered() {
    for team in [0u8, 1] {
        let mut w = empty_world();
        let hq = w.buildings.iter().find(|b| b.team == team && b.kind == BuildingKind::Hq).expect("an HQ").clone();
        // Along the edge of the base, clear of the HQ's own icon.
        let near = |dz: f32| (hq.x, hq.z + dz);
        let forward = (0.0, 0.0);
        let mut put = |id: u32, kind: BuildingKind, (x, z): (f32, f32)| {
            w.buildings.push(PlacedBuilding { id, kind, x, z, hp: 500.0, ..hq.clone() });
        };
        put(9001, BuildingKind::BaseBunker, near(25.0));
        put(9002, BuildingKind::Barracks, near(-25.0));
        put(9003, BuildingKind::TankDepot, forward);
        w.buildings.retain(|b| b.id >= 9001 || b.id == hq.id);
        let [bezel, tactical] = draw(w, Some(team), pov_of(team), &[], 0.0);
        for map in [&bezel, &tactical] {
            assert!(!plain(map, near(0.0), 3.0), "team {team}: the HQ");
            assert!(plain(map, near(25.0), 6.0), "team {team}: no bunker");
            assert!(!plain(map, forward, 3.0), "team {team}: a building out on the field");
        }
        assert!(plain(&bezel, near(-25.0), 6.0), "team {team}: no barracks in the corner");
        assert!(!plain(&tactical, near(-25.0), 3.0), "team {team}: it is there to be clicked");
    }
}

/// Where the map has sectors, a base is its HQ's sector and nothing else.
#[test]
fn a_building_past_the_edge_of_the_base_sector_is_on_the_field() {
    let mut map = crate::fog::tests::flat_map();
    // Two halves: the first player's base, and the rest.
    let sectors = (0..128 * 128).map(|i| if i % 128 < 32 { 1 } else { 2 }).collect();
    map.territory = Some(TerritoryGrid { width: 128, height: 128, sectors });
    let w = SimWorld::from_map(map, 7);
    let hq = w.buildings.iter().find(|b| b.owner == 0 && b.kind == BuildingKind::Hq).expect("an HQ");
    let at = |x: f32| PlacedBuilding { kind: BuildingKind::MotorPool, x, ..hq.clone() };
    assert!(!building_on_map(&w, &at(-70.0), false));
    // 20 m on, across the border.
    assert!(building_on_map(&w, &at(-60.0), false));
    assert!(building_on_map(&w, &at(-70.0), true));
}

const ROLES: [SquadRole; 8] = [
    SquadRole::LineInfantry,
    SquadRole::Pioneer,
    SquadRole::Sniper,
    SquadRole::MachineGun,
    SquadRole::Mortar,
    SquadRole::AtGun,
    SquadRole::ScoutVehicle,
    SquadRole::LightTank,
];

/// No two kinds of squad look alike on either map, for either team, own and enemy.
#[test]
fn squads_are_told_apart_by_what_they_are() {
    for viewer in [0u8, 1] {
        for owner in [0u8, 1] {
            let mut w = empty_world();
            w.buildings.clear();
            let at = |i: usize| ((i % 4) as f32 * 40.0 - 60.0, (i / 4) as f32 * 40.0 - 20.0);
            for (i, role) in ROLES.into_iter().enumerate() {
                squad_at(&mut w, owner, role, at(i).0, at(i).1);
            }
            for (which, map) in draw(w, Some(viewer), crate::FogPov::ObserverAll, &[], 0.0).iter().enumerate() {
                let looks: Vec<_> = (0..ROLES.len()).map(|i| around(map, at(i), 5.0)).collect();
                for (i, a) in looks.iter().enumerate() {
                    for (j, b) in looks.iter().enumerate().skip(i + 1) {
                        let differ = a.iter().zip(b).filter(|(a, b)| a != b).count() as f32 / a.len() as f32;
                        let (a, b) = (ROLES[i], ROLES[j]);
                        assert!(differ > 0.1, "map {which}, {owner} seen by {viewer}: {a:?} and {b:?}, {differ:.2}");
                    }
                }
            }
        }
    }
}

/// Selected, in a fire fight and running home each show on both maps, at rest none of them.
#[test]
fn a_squads_state_shows_on_both_maps() {
    for team in [0u8, 1] {
        let mut w = empty_world();
        w.buildings.clear();
        let mut foot = |x: f32| squad_at(&mut w, team, SquadRole::LineInfantry, x, 0.0);
        let (_rest, chosen, fighting, running) = (foot(-60.0), foot(-20.0), foot(20.0), foot(60.0));
        w.squads.get_mut(&fighting).unwrap().last_combat_tick = Some(w.tick - 1);
        w.squads.get_mut(&running).unwrap().retreating = true;
        // At 0 s the retreat flashes white and the selection's pulse is white as well.
        let white = [255, 255, 255];
        for (which, map) in draw(w, Some(team), pov_of(team), &[chosen], 0.0).iter().enumerate() {
            let rim = |x: f32, rgb: [u8; 3]| map.count((x, 0.0), 12.0, rgb);
            for (x, rgb, want) in [
                (-60.0, white, false),
                (-60.0, FIGHTING_RGB, false),
                (-20.0, white, true),
                (20.0, FIGHTING_RGB, true),
                (60.0, white, true),
            ] {
                // A tactical badge also has a white mark for a retreat, far fewer texels than a rim.
                let texels = rim(x, rgb);
                assert_eq!(texels > 60, want, "map {which}, team {team}, at {x}: {texels} texels of {rgb:?}");
            }
        }
    }
}

/// The stripes of a cut-off sector are a hint: seen, but nowhere near as loud as an icon.
#[test]
fn the_cut_off_stripes_stay_under_the_icons() {
    for ground in [[60.0; 3], [110.0; 3], [170.0; 3]] {
        let cut = SectorStyle { owner: Some(0), supplied: false, ..default() };
        let [wash, stripe] = [0.0, 1.0].map(|hatch| sector_fill_rgb(ground, cut, 0, false, hatch));
        let step = (0..3).map(|c| (stripe[c] - wash[c]).abs()).fold(0.0, f32::max);
        let icon = (0..3).map(|c| (240.0 - wash[c]).abs()).fold(0.0, f32::max);
        assert!((15.0..60.0).contains(&step), "{ground:?}: {step}");
        assert!(icon > 60.0 && icon > step, "{ground:?}: {icon} over {step}");
    }
}

/// Both maps of `w`, turned by `turn`, as the match's own system draws them. With `art`, the game's
/// symbol of every squad there is a white block; with `tactical`, the tactical map is open.
fn drawn_with(w: &SimWorld, art: bool, tactical: bool, turn: f32) -> [Drawn; 2] {
    use bevy::ecs::system::RunSystemOnce;
    let mut images = Assets::<Image>::default();
    let mut state = init_minimap_state(w.map(), None, 512, &mut images);
    state.turn = turn;
    let mut icons = UiIconBank::default();
    if art {
        let rgba = (0..36 * 36).flat_map(|i| if (4..32).contains(&(i % 36)) { [255; 4] } else { [0; 4] }).collect();
        let block = images.add(crate::ui_chrome::ui_texture(36, 36, rgba, true));
        for sq in w.squads.values() {
            let symbol = crate::unit_banner::banner_symbol(sq, w.players[usize::from(sq.owner)].faction);
            icons.handles.insert(symbol.to_string(), block.clone());
        }
    }
    let mut ecs = World::new();
    ecs.insert_resource(Time::<()>::default());
    ecs.insert_resource(crate::m21_render_clarity_tests::sim_with(w.clone(), crate::FogPov::ObserverAll));
    ecs.insert_resource(PlayerControlState { show_tactical_map: tactical, ..default() });
    ecs.insert_resource(state);
    ecs.insert_resource(images);
    ecs.insert_resource(icons);
    ecs.run_system_once(update_minimap_texture).unwrap();
    let state = ecs.resource::<MinimapState>();
    [&state.minimap, &state.tactical].map(|map| Drawn { rgba: map.last_frame.clone(), layout: map.layout })
}

/// The corner minimap wears the retail symbol of a squad's banner like the tactical map, whether
/// that one is open or not, and the symbol of its class where the game's art is missing.
#[test]
fn both_maps_wear_the_retail_symbol() {
    let mut w = empty_world();
    w.buildings.clear();
    squad_at(&mut w, 0, SquadRole::MachineGun, 0.0, 0.0);
    // The middle of the plate, all of it under the block.
    let white = |map: &Drawn| {
        let spots = around(map, (0.0, 0.0), 1.5);
        spots.iter().filter(|rgb| rgb.iter().all(|c| *c >= 245)).count() as f32 / spots.len() as f32
    };
    for tactical in [false, true] {
        let [retail, class] = [true, false].map(|art| drawn_with(&w, art, tactical, 0.0));
        for map in 0..=usize::from(tactical) {
            let (retail, class) = (white(&retail[map]), white(&class[map]));
            assert!(retail > 0.95 && class < 0.9, "map {map}, tactical open: {tactical}: {retail} and {class}");
        }
    }
}

/// On a map that turns with the camera a squad stands upright with all that is about it, its
/// health bar under it and what it does at its upper right: turned back, the picture round it is
/// the one of the map that does not turn.
#[test]
fn a_squad_stands_upright_on_a_turned_map() {
    let mut w = empty_world();
    w.buildings.clear();
    let id = squad_at(&mut w, 0, SquadRole::Mortar, 0.0, 0.0);
    for hp in &mut w.squads.get_mut(&id).unwrap().model_hps {
        *hp *= 0.6;
    }
    let level = drawn_with(&w, true, true, 0.0);
    for turn in [std::f32::consts::FRAC_PI_2, std::f32::consts::PI, 0.7] {
        for (which, (level, tilted)) in level.iter().zip(drawn_with(&w, true, true, turn)).enumerate() {
            let k = level.layout.icon_scale();
            let mid = level.layout.size as f32 * 0.5;
            let at = |map: &Drawn, (x, y): (f32, f32)| -> [u8; 3] {
                let (x, y) = ((mid + x).round() as usize, (mid + y).round() as usize);
                map.rgba[(y * map.layout.size + x) * 4..][..3].try_into().unwrap()
            };
            let reach = (18.0 * k) as i32;
            let (mut all, mut wrong, mut upside_down) = (0, 0, 0);
            for (x, y) in (-reach..=reach).flat_map(|y| (-reach..=reach).map(move |x| (x as f32, y as f32))) {
                let want = at(level, (x, y));
                let far = |got: [u8; 3]| usize::from((0..3).any(|c| want[c].abs_diff(got[c]) > 90));
                all += usize::from(want != level.at((60.0, 60.0)));
                // The screen turns the picture by `turn`, so a spot on it is this one of the picture.
                wrong += far(at(&tilted, turned((x, y), -turn)));
                upside_down += far(at(&tilted, (x, y)));
            }
            let share = |n: usize| n as f32 / all as f32;
            assert!(share(wrong) < 0.12, "map {which} turned by {turn}: {} is out of place", share(wrong));
            assert!(share(upside_down) > 2.0 * share(wrong), "map {which}, {turn}: it does turn");
        }
    }
}
