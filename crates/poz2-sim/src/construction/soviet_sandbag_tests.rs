//! One Soviet sandbag wall gives a whole Conscript squad green cover.
use crate::construction::sandbag_lines::{
    SANDBAG_COVER_REACH_M, SOVIET_SANDBAG_HALF_LEN_M, SOVIET_SANDBAG_LEN_M, WALL_SANDBAG_HALF_DEPTH_M,
    WALL_SANDBAG_HALF_LEN_M,
};
use crate::*;

const WALL_X: f32 = 40.0;
const WALL_Z: f32 = 40.0;

fn world(db: ArmyStatsDb) -> SimWorld {
    let mut map = gameplay_tests::test_map(false);
    map.cover.width = 128;
    map.cover.height = 128;
    map.cover.cells = vec![0; 128 * 128];
    let mut w = SimWorld::from_map_with_setup(
        map,
        db,
        &MatchSetup {
            seed: 943,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
    );
    w.players[0].resources.manpower = 5000.0;
    w.players[0].popcap_max = 500;
    w
}

/// A six-man Conscript squad at `(x, z)`.
fn conscripts(w: &mut SimWorld, x: f32, z: f32) -> SquadId {
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    assert!(lays_wide_sandbags(&w.squads[&id]), "Conscripts");
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.target_pos = None;
    sq.waypoints.clear();
    assert_eq!(sq.models, 6);
    id
}

/// Conscripts lay one wall and take cover behind it: every man stands in green cover, side by
/// side along the bags. With the retail archive and without.
#[test]
fn six_conscripts_stand_in_green_cover_behind_one_wall() {
    let mut dbs = vec![ArmyStatsDb::defaults()];
    if let Some(l) = crate::combat::veterancy_and_ballistics_tests::live() {
        dbs.push(l.db.clone());
    }
    for db in dbs {
        let mut w = world(db);
        let id = conscripts(&mut w, WALL_X, WALL_Z + 8.0);
        w.apply_commands(
            0,
            &[SimCommand::BuildFieldDefense {
                squad_id: id,
                kind: FieldDefenseKind::Sandbags,
                x: WALL_X,
                z: WALL_Z,
                yaw: 0.0,
            }],
        );
        for _ in 0..120 * SIM_TICK_HZ {
            w.step();
            if w.field_defenses.iter().any(|d| d.build_progress >= 1.0) {
                break;
            }
        }
        let wall = w.field_defenses.last().expect("a wall").clone();
        assert!(wall.build_progress >= 1.0, "built");
        assert_eq!(w.sandbag_half_len(wall.id), SOVIET_SANDBAG_HALF_LEN_M);
        assert_eq!(w.sandbag_half_depth(wall.id), WALL_SANDBAG_HALF_DEPTH_M);

        w.apply_commands(
            0,
            &[SimCommand::Move {
                squad_id: id,
                x: WALL_X,
                z: WALL_Z + 2.0,
                facing: Some(std::f32::consts::PI),
            }],
        );
        for _ in 0..20 * SIM_TICK_HZ {
            w.step();
        }
        let sq = &w.squads[&id];
        assert!(sq.target_pos.is_none(), "arrived");
        assert_eq!(sq.cover, CoverLevel::Heavy);
        let line = WALL_Z + WALL_SANDBAG_HALF_DEPTH_M + COVER_HUG_GAP_M;
        let men = SimWorld::model_positions(sq);
        assert_eq!(men.len(), 6);
        for &(x, z) in &men {
            assert_eq!(w.cover_at(x, z), CoverLevel::Heavy, "({x}, {z}) of {men:?}");
            assert!((z - line).abs() < 0.1, "front rank: ({x}, {z})");
            assert!(
                (x - WALL_X).abs() <= SOVIET_SANDBAG_HALF_LEN_M + 0.15,
                "behind the bags: ({x}, {z})"
            );
        }
    }
}

/// The seventh man of an upgraded squad kneels in the front rank with the others.
#[test]
fn the_seventh_conscript_is_covered_too() {
    let mut w = world(ArmyStatsDb::defaults());
    w.field_defenses.push(FieldDefense {
        id: 7,
        owner: 0,
        team: 0,
        faction: Faction::Soviet,
        kind: FieldDefenseKind::Sandbags,
        x: WALL_X,
        z: WALL_Z,
        yaw: 0.0,
        hp: 220.0,
        max_hp: 220.0,
        build_progress: 1.0,
        build_time_secs: 0.0,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: BunkerUpgrade::None,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    });
    // What a finished wall lays.
    let (len, depth) = (w.sandbag_half_len(7), w.sandbag_half_depth(7));
    w.stamp_heavy_cover_strip(WALL_X, WALL_Z, 0.0, len, depth + SANDBAG_COVER_REACH_M);
    let dots = w.preview_formation(WALL_X, WALL_Z + 2.0, std::f32::consts::PI, false, 7);
    let line = WALL_Z + WALL_SANDBAG_HALF_DEPTH_M + COVER_HUG_GAP_M;
    let front = dots.iter().filter(|d| (d.z - line).abs() < 0.05).count();
    assert_eq!((dots.len(), front), (7, 7), "{dots:?}");
    assert!(dots.iter().all(|d| d.level == 2), "{dots:?}");
}

#[test]
fn a_wall_has_its_retail_length_and_conscripts_and_engineers_lay_the_same() {
    assert_eq!(SOVIET_SANDBAG_LEN_M, 9.6);
    assert_eq!(SOVIET_SANDBAG_HALF_LEN_M, WALL_SANDBAG_HALF_LEN_M);
    assert_eq!(SOVIET_SANDBAG_HALF_LEN_M * 2.0, SOVIET_SANDBAG_LEN_M);
    assert_eq!(CONSCRIPT_SANDBAG_HALF_LEN_M, SOVIET_SANDBAG_HALF_LEN_M);
    assert_eq!(
        crate::construction::sandbag_lines::sandbag_half_extents_for(
            "sand_bag_soviet__construction__mp"
        ),
        (SOVIET_SANDBAG_HALF_LEN_M, WALL_SANDBAG_HALF_DEPTH_M)
    );
}
