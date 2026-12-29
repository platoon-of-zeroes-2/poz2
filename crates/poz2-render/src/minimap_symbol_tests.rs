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
