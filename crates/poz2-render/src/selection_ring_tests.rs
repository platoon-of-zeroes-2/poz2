//! #110: the ring under a selected soldier lies where he is drawn, every frame.

use crate::soldier_film_tests::{Stage, alone};
use crate::m20_replay_tests::flat_world;
use crate::*;

/// The farthest any ring lies from the feet of a man on the screen this frame (a man with no
/// ring, or a ring with no man, is infinitely far), and the farthest his own place in the
/// formation does.
fn off_the_feet(s: &mut Stage) -> (f32, f32) {
    let id = s.id;
    let men: Vec<Vec2> = s.film.last().unwrap().men.values().map(|m| m.at).collect();
    let (sq, places) = {
        let sim = s.world.resource::<SimResource>();
        let interp = s.world.resource::<SimPoseInterpolation>();
        let sq = sim.world.squads[&id].clone();
        let (px, pz, ..) = interp.squad_pose(&sq);
        let places = selection_rings(&sq, px, pz, true, None);
        (sq, places)
    };
    let rings = selection_rings(&sq, f32::NAN, f32::NAN, true, s.world.get_resource::<DrawnSoldierSpots>());
    let worst = |rings: &[SelectionRing]| {
        if rings.len() != men.len() {
            return f32::INFINITY;
        }
        let gap = |at: &Vec2| rings.iter().map(|r| at.distance(Vec2::new(r.x, r.z))).fold(f32::INFINITY, f32::min);
        men.iter().map(gap).fold(0.0, f32::max)
    };
    (worst(&rings), worst(&places))
}

/// Roll `secs` and hold every frame to it; the farthest the men strayed from the formation.
fn watch(s: &mut Stage, secs: f32, what: &str) -> f32 {
    let mut strayed = 0.0f32;
    for _ in 0..(secs * 60.0) as u32 {
        s.frame(1.0 / 60.0);
        let (off, place) = off_the_feet(s);
        let men = s.film.last().unwrap().men.len();
        assert!(off < 0.01, "{what}: a ring lies {off} m off its man ({men} men)");
        strayed = strayed.max(place);
    }
    strayed
}

#[test]
fn issue110_every_ring_is_under_its_man() {
    let mut s = alone(SquadRole::LineInfantry, -20.0, 0.0);
    s.world.init_resource::<DrawnSoldierSpots>();
    // They step onto the stage in the first frame.
    s.roll(0.1, 60.0);
    watch(&mut s, 0.5, "standing");
    s.walk_to(20.0, 0.0);
    let marching = watch(&mut s, 4.0, "on the march");
    assert!(marching > 0.3, "the formation's places are no use for a ring: {marching} m off");
    s.walk_to(-20.0, 10.0);
    watch(&mut s, 3.0, "about turn");
    s.kill(1);
    // The body falls and is counted out in the next frames.
    s.roll(0.5, 60.0);
    watch(&mut s, 2.0, "after a loss");
}

#[test]
fn issue110_a_squad_out_of_a_house_is_ringed_at_its_feet() {
    let mut s = alone(SquadRole::LineInfantry, 0.0, 0.0);
    s.world.init_resource::<DrawnSoldierSpots>();
    s.roll(0.1, 60.0);
    watch(&mut s, 0.5, "before");
    let id = s.id;
    s.sim().world.squads.get_mut(&id).unwrap().garrisoned_in = Some(1);
    s.roll(1.0, 60.0);
    let mut sq = s.sim().world.squads[&id].clone();
    // The sim may have turned them out of a house that is not on the map.
    sq.garrisoned_in = Some(1);
    let rings = selection_rings(&sq, 0.0, 0.0, true, s.world.get_resource::<DrawnSoldierSpots>());
    assert!(rings.is_empty(), "the house is ringed, not the floor under it: {rings:?}");
    s.sim().world.squads.get_mut(&id).unwrap().garrisoned_in = None;
    s.walk_to(12.0, 6.0);
    watch(&mut s, 3.0, "out of the door");
}

/// A man far from his squad's middle (a straggler, a crewman at his gun) has his own ring.
#[test]
fn issue110_a_straggler_has_his_ring_with_him() {
    let w = flat_world(3);
    let (id, sq) = w.squads.iter().find(|(_, s)| !s.role.is_vehicle()).unwrap();
    let mut drawn = DrawnSoldierSpots::default();
    drawn.0.insert((*id, 0), (Vec3::new(41.0, -0.6, 7.0), 0.0));
    let rings = selection_rings(sq, 0.0, 0.0, true, Some(&drawn));
    assert_eq!((rings[0].x, rings[0].z), (41.0, 7.0));
}
