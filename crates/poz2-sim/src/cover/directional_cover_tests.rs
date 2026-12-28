//! Cover from the front only, none at point-blank range, and the shield of an AT gun.
use poz2_map::portable_math::PortableMath;
use crate::combat::at_guns_and_beacons_tests::finished_defense;
use crate::cover::directional_cover::{POINT_BLANK_RANGE_M, behind_gun_shield};
use crate::*;

/// An empty field: a sandbag wall along x at the origin if `wall`, and riflemen 1.2 m south
/// of it.
fn field(wall: bool) -> (SimWorld, SquadId) {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 5,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
    );
    w.squads.clear();
    w.map_mut().cover.objects.clear();
    w.map_mut().cover.cells.fill(0);
    if wall {
        finished_defense(&mut w, 0, FieldDefenseKind::Sandbags, 0.0, 0.0, 0.0);
    }
    let men = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    gameplay_tests::place(&mut w, men, 0.0, -1.2);
    let sq = w.squads.get_mut(&men).unwrap();
    for (i, o) in sq.slot_offsets.iter_mut().enumerate() {
        *o = ((i as f32 - 2.0) * 0.6, 0.0);
    }
    sq.cover = if wall {
        CoverLevel::Heavy
    } else {
        CoverLevel::Open
    };
    (w, men)
}

fn against(w: &SimWorld, id: SquadId, x: f32, z: f32) -> CoverLevel {
    w.effective_cover_against(&w.squads[&id], x, z).0
}

#[test]
fn a_wall_is_green_cover_against_the_front_only() {
    let (w, men) = field(true);
    assert_eq!(against(&w, men, 0.0, 25.0), CoverLevel::Heavy, "in front");
    assert_eq!(
        against(&w, men, 8.0, 25.0),
        CoverLevel::Heavy,
        "a little aside"
    );
    assert_eq!(
        against(&w, men, 0.0, -25.0),
        CoverLevel::Open,
        "behind them"
    );
    assert_eq!(
        against(&w, men, 25.0, -1.2),
        CoverLevel::Open,
        "on their flank"
    );
    assert_eq!(
        against(&w, men, -25.0, -6.0),
        CoverLevel::Open,
        "behind the flank"
    );
}

/// Men turn to whoever shoots at them; the wall does not.
#[test]
fn looking_at_the_flanker_does_not_turn_the_wall() {
    let (mut w, men) = field(true);
    for facing in [0.0, 1.5, std::f32::consts::PI, -1.5] {
        let sq = w.squads.get_mut(&men).unwrap();
        sq.facing_yaw = facing;
        sq.cover_facing = Some(facing);
        // A step off the wall's band, where no man touches it, its side still decides.
        for z in [-1.2, -3.8] {
            w.squads.get_mut(&men).unwrap().z = z;
            assert_eq!(
                against(&w, men, 0.0, -25.0),
                CoverLevel::Open,
                "{facing} {z}"
            );
            assert_eq!(
                against(&w, men, 0.0, 25.0),
                CoverLevel::Heavy,
                "{facing} {z}"
            );
        }
    }
}

/// Retail `tuning.rgd` `combat.point_blank_range` 10 m.
#[test]
fn close_range_negates_directional_cover() {
    let (w, men) = field(true);
    for near in [2.0, 4.9, POINT_BLANK_RANGE_M - 1.5] {
        assert_eq!(against(&w, men, 0.0, near), CoverLevel::Open, "{near} m");
    }
    assert_eq!(
        against(&w, men, 0.0, POINT_BLANK_RANGE_M),
        CoverLevel::Heavy
    );
}

#[test]
fn a_crater_shelters_from_every_side_but_not_at_point_blank() {
    let (mut w, men) = field(false);
    w.craters.push(ShellCrater {
        id: 1,
        x: 0.0,
        z: -1.2,
        radius: 3.0,
        heavy_cover: true,
        depth: 0.5,
    });
    for (x, z) in [(0.0, 25.0), (0.0, -25.0), (25.0, 0.0), (-25.0, 0.0)] {
        assert_eq!(against(&w, men, x, z), CoverLevel::Heavy, "({x}, {z})");
    }
    assert_eq!(against(&w, men, 0.0, 3.0), CoverLevel::Open);
}

#[test]
fn a_garrison_keeps_its_cover_at_any_range() {
    let (mut w, men) = field(false);
    let sq = w.squads.get_mut(&men).unwrap();
    sq.garrisoned_in = Some(1);
    sq.cover = CoverLevel::Heavy;
    for d in [2.0, 8.0, 30.0] {
        assert_eq!(against(&w, men, d, 0.0), CoverLevel::Heavy, "{d} m");
    }
}

/// The crew of a set-up gun is behind its shield from the front, and from nowhere else.
#[test]
fn a_gun_shield_covers_the_crew_from_the_front() {
    let (mut w, _) = field(false);
    let gun = w.spawn_squad(0, SquadRole::AtGun).unwrap();
    gameplay_tests::place(&mut w, gun, 40.0, 0.0);
    let sq = w.squads.get_mut(&gun).unwrap();
    sq.facing_yaw = 0.0;
    sq.setup_progress = 1.0;
    sq.cover = CoverLevel::Open;
    let at = |w: &SimWorld, deg: f32| {
        let r = f32::to_radians(deg);
        against(w, gun, 40.0 + 30.0 * r.psin(), 30.0 * r.pcos())
    };
    for deg in [0.0, 25.0, -48.0] {
        assert_eq!(
            at(&w, deg),
            CoverLevel::Heavy,
            "{deg} degrees off the barrel"
        );
    }
    for deg in [55.0, -90.0, 180.0] {
        assert_eq!(
            at(&w, deg),
            CoverLevel::Open,
            "{deg} degrees off the barrel"
        );
    }
    w.squads.get_mut(&gun).unwrap().setup_progress = 0.9;
    assert_eq!(at(&w, 0.0), CoverLevel::Open, "not down yet");
    assert!(!behind_gun_shield(&w.squads[&gun], 40.0, 30.0));
}
