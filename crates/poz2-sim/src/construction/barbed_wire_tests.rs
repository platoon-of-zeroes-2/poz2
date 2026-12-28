//! Finished barbed wire stops everyone on foot (BUG-685): they go round it, cut it, or walk
//! through where it was cut, crushed or blown up. Nobody who builds it is left inside it.
use poz2_map::portable_math::PortableMath;
use crate::vehicles::bulletins_and_crush_tests::{built, clear_field, field, world};
use crate::*;

/// A clear north-south lane of the test map, off the capture point in its middle.
const LANE_X: f32 = 40.0;
/// Length of one piece (m), end to end.
const PIECE_M: f32 = 4.26;
const FIRST_ID: u32 = 9300;

/// A line of `pieces` finished wires of player `owner` across the lane at `z`.
fn wire_line(w: &mut SimWorld, owner: PlayerId, pieces: u32, z: f32) {
    let army = w.players[owner as usize].faction;
    let team = w.players[owner as usize].team;
    for i in 0..pieces {
        let x = LANE_X + (i as f32 - (pieces as f32 - 1.0) * 0.5) * PIECE_M;
        let id = FIRST_ID + w.field_defenses.len() as u32;
        w.field_defenses.push(FieldDefense {
            owner,
            team,
            ..built(id, army, FieldDefenseKind::BarbedWire, x, z)
        });
    }
}

fn men(w: &SimWorld, id: SquadId) -> Vec<(f32, f32)> {
    let sq = &w.squads[&id];
    let men = sq.slot_offsets.iter().take(sq.models as usize);
    men.map(|o| (sq.x + o.0, sq.z + o.1)).collect()
}

fn walk(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    let owner = w.squads[&id].owner;
    let order = SimCommand::Move {
        squad_id: id,
        x,
        z,
        facing: None,
    };
    w.apply_commands(owner, &[order]);
}

/// Step for `secs`. No man, nor the middle of `id`, may stand in or step across a wire.
/// Returns the farthest `id` strayed from the lane, and the ticks until it stood still.
fn step_checked(w: &mut SimWorld, id: SquadId, secs: u32) -> (f32, u32) {
    let (mut wide, mut took) = (0.0f32, 0);
    for t in 0..secs * SIM_TICK_HZ {
        let mut was = men(w, id);
        was.push((w.squads[&id].x, w.squads[&id].z));
        w.step();
        let mut now = men(w, id);
        now.push((w.squads[&id].x, w.squads[&id].z));
        for (a, b) in was.iter().zip(&now) {
            for wire in w.nav_grid().built_wire() {
                assert!(!wire.contains(b.0, b.1, 0.0), "a man stands in wire at {b:?}");
                assert!(!wire.segment_hits(*a, *b, 0.0), "a man went through wire, {a:?} to {b:?}");
            }
        }
        wide = wide.max((w.squads[&id].x - LANE_X).abs());
        if w.squads[&id].target_pos.is_some() {
            took = t + 1;
        }
    }
    (wide, took)
}

fn at(w: &SimWorld, id: SquadId, x: f32, z: f32) -> bool {
    dist_sq(w.squads[&id].x, w.squads[&id].z, x, z) < 1.5 * 1.5
}

#[test]
fn nobody_on_foot_crosses_finished_wire_friend_or_foe() {
    for owner in [0, 1] {
        let mut w = world(Faction::Soviet, Faction::Wehrmacht);
        let id = field(&mut w, 0, "conscript_squad_mp", LANE_X, -12.0);
        clear_field(&mut w, &[id]);
        // The player lets his men vault: wire is not for vaulting either.
        w.set_auto_vault(0, true);
        wire_line(&mut w, owner, 5, 0.0);
        w.step();
        walk(&mut w, id, LANE_X, 12.0);
        let (wide, _) = step_checked(&mut w, id, 30);
        assert!(at(&w, id, LANE_X, 12.0), "wire of player {owner}: it gets there");
        assert!(wide > 2.5 * PIECE_M, "round the end of the line: {wide:.1} m off");
    }
}

#[test]
fn wire_still_being_built_stops_nobody() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let id = field(&mut w, 0, "conscript_squad_mp", LANE_X, -12.0);
    clear_field(&mut w, &[id]);
    wire_line(&mut w, 0, 5, 0.0);
    for d in &mut w.field_defenses {
        d.build_progress = 0.6;
    }
    w.step();
    walk(&mut w, id, LANE_X, 12.0);
    let (wide, _) = step_checked(&mut w, id, 15);
    assert!(at(&w, id, LANE_X, 12.0));
    assert!(wide < 2.0, "straight on: {wide:.1} m off");
}

/// Ground closed off with wire all round is out of reach, and a squad sent there stops short
/// of it instead of running on the spot.
#[test]
fn a_ring_of_wire_keeps_a_squad_out() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let id = field(&mut w, 0, "conscript_squad_mp", LANE_X, -25.0);
    clear_field(&mut w, &[id]);
    wire_line(&mut w, 1, 4, -8.0);
    wire_line(&mut w, 1, 4, 8.0);
    for side in [-1.0f32, 1.0] {
        for i in 0..4u8 {
            let z = (f32::from(i) - 1.5) * PIECE_M;
            let next = FIRST_ID + w.field_defenses.len() as u32;
            let x = LANE_X + side * 2.0 * PIECE_M;
            let mut d = built(next, Faction::Wehrmacht, FieldDefenseKind::BarbedWire, x, z);
            d.yaw = std::f32::consts::FRAC_PI_2;
            w.field_defenses.push(d);
        }
    }
    w.step();
    walk(&mut w, id, LANE_X, 0.0);
    let (_, took) = step_checked(&mut w, id, 40);
    let inside = |p: &(f32, f32)| (p.0 - LANE_X).abs() < 8.0 && p.1.abs() < 8.0;
    assert!(!men(&w, id).iter().any(inside), "nobody got in");
    assert!(took < 35 * SIM_TICK_HZ, "it stops trying");
}

/// Wire that falls across the way of a squad on the march sends it round at once.
#[test]
fn a_squad_on_the_march_goes_round_wire_finished_ahead_of_it() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let id = field(&mut w, 0, "conscript_squad_mp", LANE_X, -20.0);
    clear_field(&mut w, &[id]);
    w.step();
    walk(&mut w, id, LANE_X, 12.0);
    step_checked(&mut w, id, 1);
    wire_line(&mut w, 1, 3, 0.0);
    let (wide, _) = step_checked(&mut w, id, 25);
    assert!(at(&w, id, LANE_X, 12.0));
    assert!(wide > 1.5 * PIECE_M, "{wide:.1} m off");
}

#[test]
fn a_retreat_leads_round_wire() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let id = field(&mut w, 0, "conscript_squad_mp", LANE_X, 20.0);
    clear_field(&mut w, &[id]);
    let hq = (w.players[0].hq_x, w.players[0].hq_z);
    // Across the straight way home, five metres on.
    let len = (hq.0 - LANE_X).phypot(hq.1 - 20.0);
    let (ux, uz) = ((hq.0 - LANE_X) / len, (hq.1 - 20.0) / len);
    for i in 0..5u8 {
        let k = (f32::from(i) - 2.0) * PIECE_M;
        let (x, z) = (LANE_X + ux * 6.0 - uz * k, 20.0 + uz * 6.0 + ux * k);
        let id = FIRST_ID + u32::from(i);
        let mut d = built(id, Faction::Wehrmacht, FieldDefenseKind::BarbedWire, x, z);
        d.yaw = (-uz).patan2(ux);
        let (ax, az) = crate::protocol::defense_axis(d.yaw);
        if (ax * ux + az * uz).abs() > 0.1 {
            d.yaw = -d.yaw;
        }
        w.field_defenses.push(d);
    }
    w.step();
    w.apply_commands(0, &[SimCommand::Retreat { squad_id: id }]);
    step_checked(&mut w, id, 60);
    let s = &w.squads[&id];
    assert!(!s.retreating, "home by now, at ({:.0}, {:.0})", s.x, s.z);
    assert!(dist_sq(s.x, s.z, hq.0, hq.1) < 40.0 * 40.0);
}

/// Cutters kneel beside the wire, not in it, and the way through is open the tick it falls.
#[test]
fn wire_cutters_open_the_way_at_once() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let id = field(&mut w, 0, "combat_engineer_squad_mp", LANE_X, -12.0);
    clear_field(&mut w, &[id]);
    w.squads.get_mut(&id).unwrap().has_minesweeper = true;
    wire_line(&mut w, 1, 7, 0.0);
    w.step();
    assert!(!w.nav_grid().leg_clear_for((LANE_X, -4.0), (LANE_X, 4.0), NavAgent::Infantry));
    assert!(w.cut_wire_at(id, (LANE_X, 0.0), 2.0), "sent to cut it");
    let mut ticks = 0;
    while w.field_defenses.iter().all(|d| !d.destroyed) {
        step_checked(&mut w, id, 1);
        ticks += 1;
        assert!(ticks < 30, "the wire falls");
    }
    assert!(
        w.nav_grid().leg_clear_for((LANE_X, -4.0), (LANE_X, 4.0), NavAgent::Infantry),
        "open the tick it is cut"
    );
    walk(&mut w, id, LANE_X, 12.0);
    let (wide, _) = step_checked(&mut w, id, 15);
    assert!(at(&w, id, LANE_X, 12.0));
    assert!(wide < 3.0, "through the gap: {wide:.1} m off");
}

/// Any vehicle flattens Razor Wire, only a medium one the reinforced fence; infantry walks
/// through the gap.
#[test]
fn a_vehicle_crushes_a_way_through_for_infantry() {
    for (army, sbps, crushes) in [
        (Faction::Wehrmacht, "m3a1_scout_car_squad_mp", true),
        (Faction::Okw, "m3a1_scout_car_squad_mp", false),
        (Faction::Okw, "t_34_76_squad_mp", true),
    ] {
        let mut w = world(Faction::Soviet, army);
        let tank = field(&mut w, 0, sbps, LANE_X, -14.0);
        let id = field(&mut w, 0, "conscript_squad_mp", LANE_X - 12.0, -20.0);
        clear_field(&mut w, &[tank, id]);
        wire_line(&mut w, 1, 7, 0.0);
        w.step();
        walk(&mut w, tank, LANE_X, 25.0);
        step_checked(&mut w, id, 15);
        let middle = |w: &SimWorld| w.field_defenses[3].destroyed;
        assert_eq!(middle(&w), crushes, "{sbps} at wire of {army:?}");
        let open = w
            .nav_grid()
            .leg_clear_for((LANE_X, -4.0), (LANE_X, 4.0), NavAgent::Infantry);
        assert_eq!(open, crushes, "{sbps} at wire of {army:?}");
    }
}

#[test]
fn wire_blown_up_opens_the_same_tick() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    clear_field(&mut w, &[]);
    wire_line(&mut w, 1, 3, 0.0);
    w.step();
    assert_eq!(w.nav_grid().built_wire().len(), 3);
    w.field_defenses[1].destroyed = true;
    w.step();
    assert_eq!(w.nav_grid().built_wire().len(), 2);
    assert!(w.nav_grid().leg_clear_for((LANE_X, -4.0), (LANE_X, 4.0), NavAgent::Infantry));
}

/// Whoever builds wire walks away from it: all his men stand on one side of it, out of its
/// box, and none of them jumped there.
#[test]
fn the_builders_of_wire_are_not_trapped_by_it() {
    for (army, sbps) in [
        (Faction::Soviet, "combat_engineer_squad_mp"),
        (Faction::Wehrmacht, "pioneer_squad_mp"),
        (Faction::Okw, "assault_pioneer_squad_mp"),
        (Faction::UsForces, "rear_echelon_squad_mp"),
    ] {
        for from in [-10.0f32, 10.0] {
            let allied = matches!(army, Faction::Soviet | Faction::UsForces);
            let mut w = if allied {
                world(army, Faction::Wehrmacht)
            } else {
                world(Faction::Soviet, army)
            };
            let owner = u32::from(!allied) as PlayerId;
            let id = field(&mut w, owner, sbps, LANE_X, from);
            clear_field(&mut w, &[id]);
            // Pieces to both sides already, so that the way round is long.
            wire_line(&mut w, owner, 7, 0.0);
            w.field_defenses.remove(3);
            w.step();
            let order = SimCommand::BuildFieldDefense {
                squad_id: id,
                kind: FieldDefenseKind::BarbedWire,
                x: LANE_X,
                z: 0.0,
                yaw: 0.0,
            };
            w.apply_commands(owner, &[order]);
            let who = format!("{sbps} from {from}");
            let mut done = 0;
            for _ in 0..90 * SIM_TICK_HZ {
                let was = men(&w, id);
                w.step();
                for (a, b) in was.iter().zip(men(&w, id)) {
                    let step = (a.0 - b.0).phypot(a.1 - b.1);
                    assert!(step < 1.0, "{who}: a man jumped {step:.2} m");
                }
                let up = w.field_defenses.last().is_some_and(|d| d.build_progress >= 0.999);
                done += u32::from(up);
                if done > 6 * SIM_TICK_HZ {
                    break;
                }
            }
            assert!(done > 0, "{who}: the wire gets built");
            assert_eq!(w.nav_grid().built_wire().len(), 7, "{who}");
            for p in men(&w, id) {
                assert!(p.1 * from > 0.0, "{who}: a man was left beyond the wire at {p:?}");
                assert!(!w.nav_grid().is_foot_wall_world(p.0, p.1), "{who}: in the wire at {p:?}");
            }
            walk(&mut w, id, LANE_X, from * 2.0);
            step_checked(&mut w, id, 10);
            assert!(at(&w, id, LANE_X, from * 2.0), "{who}: walks away");
        }
    }
}

/// A dragged line, piece after piece: nobody is shut off from his squad by the last one.
#[test]
fn a_line_of_wire_leaves_its_builders_on_their_side() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let id = field(&mut w, 0, "combat_engineer_squad_mp", LANE_X, -10.0);
    clear_field(&mut w, &[id]);
    let line: Vec<SimCommand> = (0..4u8)
        .map(|i| SimCommand::BuildFieldDefense {
            squad_id: id,
            kind: FieldDefenseKind::BarbedWire,
            x: LANE_X + (f32::from(i) - 1.5) * PIECE_M,
            z: 0.0,
            yaw: 0.0,
        })
        .collect();
    w.apply_commands(0, &line);
    assert_eq!(w.field_defenses.len(), 4);
    let mut ticks = 0;
    while w.nav_grid().built_wire().len() < 4 {
        let was = men(&w, id);
        w.step();
        for (a, b) in was.iter().zip(men(&w, id)) {
            assert!((a.0 - b.0).phypot(a.1 - b.1) < 1.0, "a man jumped");
        }
        ticks += 1;
        assert!(ticks < 240 * SIM_TICK_HZ, "the line gets built");
    }
    step_checked(&mut w, id, 6);
    let sides: Vec<bool> = men(&w, id).iter().map(|p| p.1 < 0.0).collect();
    assert!(sides.iter().all(|&s| s == sides[0]), "all on one side: {:?}", men(&w, id));
}

/// Men caught in the box of wire that somebody else finishes walk out of it.
#[test]
fn a_squad_standing_where_wire_goes_up_walks_out_of_it() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let id = field(&mut w, 0, "conscript_squad_mp", LANE_X, 0.3);
    clear_field(&mut w, &[id]);
    w.step();
    wire_line(&mut w, 1, 3, 0.0);
    for _ in 0..10 * SIM_TICK_HZ {
        let was = men(&w, id);
        w.step();
        for (a, b) in was.iter().zip(men(&w, id)) {
            assert!((a.0 - b.0).phypot(a.1 - b.1) < 1.0, "a man jumped");
        }
    }
    for p in men(&w, id) {
        assert!(!w.nav_grid().is_foot_wall_world(p.0, p.1), "still in it at {p:?}");
    }
    walk(&mut w, id, LANE_X, 15.0);
    for _ in 0..25 * SIM_TICK_HZ {
        w.step();
    }
    assert!(at(&w, id, LANE_X, 15.0));
    let all = men(&w, id);
    assert!(all.iter().all(|p| p.1 > 5.0), "with all its men: {all:?}");
}

/// A saved match knows its wire, and plays on the same.
#[test]
fn wire_survives_a_snapshot() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let id = field(&mut w, 0, "conscript_squad_mp", LANE_X, -12.0);
    clear_field(&mut w, &[id]);
    wire_line(&mut w, 1, 5, 0.0);
    walk(&mut w, id, LANE_X, 12.0);
    step_checked(&mut w, id, 2);
    let saved = w.snapshot_bytes().expect("saved");
    let mut again = SimWorld::from_snapshot_bytes(&saved).expect("loaded");
    assert_eq!(again.nav_grid().built_wire(), w.nav_grid().built_wire());
    for _ in 0..10 * SIM_TICK_HZ {
        w.step();
        again.step();
    }
    assert_eq!(w.state_hash(), again.state_hash());
}
