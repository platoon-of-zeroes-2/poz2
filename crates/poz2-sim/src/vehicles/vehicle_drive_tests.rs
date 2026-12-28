//! Milestone 85 gates: vehicles get where they are sent (BUG-594, 596, 597), whatever stands
//! about, OKW's supply trucks to a site they can reach (BUG-595), and a tank that turns beside
//! a house stays off it (BUG-599).
use poz2_map::portable_math::PortableMath;
use crate::movement::infantry_gait_tests::{gap, live_world, set_down, stand, steps, world};
use crate::movement::infantry_way_finding_tests::{bare, Dice};
use crate::*;
use crate::garrison::house_footprints::HouseBox;
use crate::vehicles::vehicle_drive::{route_round, Solid};
use crate::pathing::NavAgent;

/// The middle of the lot: out of reach of both bases.
const LOT: (f32, f32) = (-12.0, 0.0);

/// A structure of `kind` in the way at `at`; its radius.
fn put_post(w: &mut SimWorld, at: (f32, f32), kind: BuildingKind) -> f32 {
    let mut post = w.buildings.iter().find(|b| b.owner == 0).unwrap().clone();
    (post.id, post.kind) = (900 + w.buildings.len() as u32, kind);
    (post.x, post.z) = at;
    let r = building_obstacle_radius(kind);
    w.nav.set_obstacle_disc(at.0, at.1, r, true);
    w.buildings.push(post);
    r
}

/// A hedge from `a` to `b`.
fn put_hedge(w: &mut SimWorld, a: (f32, f32), b: (f32, f32)) {
    let (dx, dz) = (b.0 - a.0, b.1 - a.1);
    let mid = (0.5 * (a.0 + b.0), 0.5 * (a.1 + b.1));
    let long = 0.5 * dx.phypot(dz);
    w.nav
        .set_obstacle_rect(mid.0, mid.1, long, 0.8, dz.patan2(dx), true);
}

/// Vehicle `id` is sent to `to`, tail first if it goes `back`.
fn send(w: &mut SimWorld, id: SquadId, to: (f32, f32), back: bool) {
    let (squad_id, (x, z), facing) = (id, to, None);
    let order = if back {
        SimCommand::ReverseMove { squad_id, x, z }
    } else {
        SimCommand::Move {
            squad_id,
            x,
            z,
            facing,
        }
    };
    let owner = w.squads[&id].owner;
    w.apply_commands(owner, &[order]);
}

/// Where vehicle `id`, sent to `to`, is after every tick until its order is over, for at most
/// `secs`.
fn drive(w: &mut SimWorld, id: SquadId, to: (f32, f32), back: bool, secs: f32) -> Vec<(f32, f32)> {
    send(w, id, to, back);
    let mut track = vec![(w.squads[&id].x, w.squads[&id].z)];
    while w.squads[&id].target_pos.is_some() && (track.len() as f32) * SIM_DT < secs {
        w.step();
        track.push((w.squads[&id].x, w.squads[&id].z));
    }
    track
}

/// What no vehicle drives through, strewn over 50 by 50 metres round [`LOT`]: houses, base
/// structures, hedges and trees.
fn lot(seed: u64) -> (SimWorld, Dice) {
    use std::f32::consts::PI;
    let mut dice = Dice(seed.wrapping_mul(0x2545_f491_4f6c_dd1d));
    let mut w = bare(None);
    let spot = |dice: &mut Dice| {
        let p = dice.spot(25.0);
        (LOT.0 + p.0, LOT.1 + p.1)
    };
    let tilt = [0.0, dice.between(0.0, PI)][dice.of(2)];
    for k in 0..dice.of(6) {
        let (x, z) = spot(&mut dice);
        let (half_w, half_d) = (dice.between(2.0, 9.0), dice.between(2.0, 6.0));
        let id = 50 + k as u32;
        w.world_buildings.push(WorldBuilding {
            id,
            entity_id: id,
            x,
            z,
            radius: half_w.phypot(half_d),
            hp: 1000.0,
            max_hp: 1000.0,
            num_slots: 12,
            num_squad_slots: 1,
            half_w,
            half_d,
            footprint_yaw: tilt + dice.of(4) as f32 * PI / 2.0,
            ..Default::default()
        });
    }
    let kinds = [
        BuildingKind::Barracks,
        BuildingKind::MotorPool,
        BuildingKind::BaseBunker,
    ];
    for _ in 0..dice.of(4) {
        let at = spot(&mut dice);
        put_post(&mut w, at, kinds[dice.of(3)]);
    }
    for _ in 0..dice.of(6) {
        let (x, z) = spot(&mut dice);
        let yaw = tilt + dice.of(4) as f32 * PI / 2.0;
        let long = dice.between(2.0, 10.0);
        w.nav.set_obstacle_rect(x, z, long, 0.8, yaw, true);
    }
    for _ in 0..dice.of(6) {
        let ((x, z), r) = (spot(&mut dice), dice.between(0.8, 3.0));
        w.nav.set_obstacle_disc(x, z, r, true);
    }
    w.bake_house_nav();
    steps(&mut w, 1);
    (w, dice)
}

/// A hull fits at `p`: 1.95 m off everything.
fn fits(w: &SimWorld, p: (f32, f32), agent: NavAgent) -> bool {
    let house = |b: &WorldBuilding| {
        let mut h = HouseBox::of(b);
        h.half = (h.half.0 + 1.6, h.half.1 + 1.6);
        h.holds(p)
    };
    !w.nav.is_blocked_world_for(p.0, p.1, agent)
        && !w.world_buildings.iter().any(house)
        && w.structure_footprints()
            .iter()
            .all(|d| gap(p, (d.0, d.1)) >= d.2 + 1.95)
}

/// One way of a vehicle.
#[derive(Debug, Clone)]
struct Trip {
    role: SquadRole,
    back: bool,
    from: (f32, f32),
    to: (f32, f32),
    /// Where its order ended, or where it was when the time was up.
    end: (f32, f32),
    over: bool,
    secs: f32,
    /// The planned way (m).
    way: f32,
    /// The longest time (s) it spent within four metres of one spot.
    stood: f32,
    /// How often it changed between forward and back, or from side to side.
    turns: usize,
    /// The most (m) it was moved in a tick beyond what its engine did.
    jump: f32,
    /// How often it stood for a single tick in full drive.
    hitches: usize,
}

/// A vehicle is sent about the lot three times. `see` is shown every tick of every trip.
fn trips(seed: u64, mut see: impl FnMut(&SimWorld, usize, SquadId, (f32, f32))) -> Vec<Trip> {
    let (mut w, mut dice) = lot(seed);
    let roles = [
        SquadRole::ScoutVehicle,
        SquadRole::Halftrack,
        SquadRole::LightTank,
        SquadRole::AssaultGun,
        SquadRole::TankDestroyer,
    ];
    let role = roles[dice.of(roles.len())];
    let id = stand(&mut w, 0, role, (-45.0, 0.0), 0.0);
    let agent = w.squads[&id].nav_agent();
    let find = |w: &SimWorld, dice: &mut Dice, ok: &dyn Fn((f32, f32)) -> bool| {
        (0..200)
            .map(|_| dice.spot(25.0))
            .map(|p| (LOT.0 + p.0, LOT.1 + p.1))
            .find(|p| fits(w, *p, agent) && ok(*p))
    };
    let Some(at) = find(&w, &mut dice, &|_| true) else {
        return Vec::new();
    };
    set_down(&mut w, id, at, dice.between(-3.0, 3.0));
    steps(&mut w, 8);
    let mut trips = Vec::new();
    for _ in 0..3 {
        let sq = &w.squads[&id];
        let from = (sq.x, sq.z);
        let reach = w.nav.reach_from_for(from.0, from.1, agent);
        let far = |p: (f32, f32)| gap(p, from) > 4.0 && reach.contains(p.0, p.1);
        let Some(to) = find(&w, &mut dice, &far) else {
            continue;
        };
        let back = dice.of(4) == 0;
        send(&mut w, id, to, back);
        let mut way = 0.0;
        let mut last = from;
        for p in &w.squads[&id].waypoints {
            way += gap(last, *p);
            last = *p;
        }
        let mut trip = Trip {
            role,
            back,
            from,
            to,
            end: from,
            over: false,
            secs: 0.0,
            way,
            stood: 0.0,
            turns: 0,
            jump: 0.0,
            hitches: 0,
        };
        let mut track = vec![from];
        let mut mark = 0;
        see(&w, trips.len(), id, to);
        for tick in 1..=120 * SIM_TICK_HZ as usize {
            let was = w.squads[&id].cur_speed;
            w.step();
            see(&w, trips.len(), id, to);
            let sq = &w.squads[&id];
            let at = (sq.x, sq.z);
            let step = gap(at, trip.end);
            trip.jump = trip.jump.max(step - was.max(sq.cur_speed) * SIM_DT);
            trip.end = at;
            track.push(at);
            while gap(track[mark], at) > 4.0 {
                mark += 1;
            }
            trip.stood = trip.stood.max((tick - mark) as f32 * SIM_DT);
            trip.secs = tick as f32 * SIM_DT;
            if sq.target_pos.is_none() {
                trip.over = true;
                break;
            }
        }
        let strides: Vec<f32> = track.windows(2).map(|s| gap(s[0], s[1])).collect();
        let hitch = |s: &&[f32]| s[0] > 0.3 && s[1] < 0.05 && s[2] > 0.3;
        trip.hitches = strides.windows(3).filter(hitch).count();
        let steps: Vec<(f32, f32)> = track
            .windows(2)
            .map(|s| (s[1].0 - s[0].0, s[1].1 - s[0].1))
            .filter(|s| s.0.phypot(s.1) > 0.03)
            .collect();
        let about = |s: &&[(f32, f32)]| s[0].0 * s[1].0 + s[0].1 * s[1].1 < 0.0;
        trip.turns = steps.windows(2).filter(about).count();
        trips.push(trip);
    }
    trips
}

/// What is wrong with a trip, if anything. A spot in the clearance of a house is as good as
/// reached at its rim.
fn wrong(t: &Trip) -> Option<&'static str> {
    if !t.over || t.stood >= 15.0 {
        Some("hung")
    } else if gap(t.end, t.to) > 5.5 {
        Some("gave up")
    } else {
        (t.jump > 0.3).then_some("was shoved")
    }
}

/// Every trip of `seeds`, with its lot.
fn all_trips(seeds: &[u64]) -> Vec<(u64, usize, Trip)> {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    let (next, all) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    let run = || {
        while let Some(&seed) = seeds.get(next.fetch_add(1, Relaxed)) {
            let some = trips(seed, |_, _, _, _| ()).into_iter().enumerate();
            let some: Vec<_> = some.map(|(k, t)| (seed, k, t)).collect();
            all.lock().unwrap().extend(some);
        }
    };
    std::thread::scope(|s| {
        for _ in 0..8 {
            // A world is too big for the stack a thread usually gets.
            let big = std::thread::Builder::new().stack_size(64 << 20);
            big.spawn_scoped(s, run).unwrap();
        }
    });
    let mut all = all.into_inner().unwrap();
    all.sort_by_key(|t| (t.0, t.1));
    all
}

/// The lots where one hung or hitched while this was written, and eighty others.
#[test]
fn bug594_vehicles_get_where_they_are_sent() {
    let found = [
        179, 216, 318, 930, 1332, 1365, 1532, 1671, 1704, 1710, 1932, 2118, 2515, 3158, 5239, 5618,
    ];
    let seeds: Vec<u64> = (0..80).chain(found).collect();
    let all = all_trips(&seeds);
    assert!(all.len() > 250, "{} trips", all.len());
    let tell = |(seed, k, t): &(u64, usize, Trip)| {
        let gear = if t.back { ", tail first," } else { "" };
        let trip = format!("{:?}{gear} from {:?} to {:?}", t.role, t.from, t.to);
        wrong(t).map(|what| format!("lot {seed}, trip {k}: a {trip} {what}: {t:?}"))
    };
    let bad: Vec<String> = all.iter().filter_map(tell).collect();
    assert!(bad.is_empty(), "{bad:#?}");
    // Nor do they dawdle, or go to and fro.
    let sum = |of: fn(&Trip) -> f32| all.iter().map(|t| of(&t.2)).sum::<f32>();
    let pace = sum(|t| t.way) / sum(|t| t.secs);
    assert!(pace > 2.8, "{pace} m/s");
    let dithers = all.iter().filter(|t| t.2.turns > 3).count();
    assert!(dithers * 30 < all.len(), "{dithers} of {} trips", all.len());
    // One that planned its way anew at speed stood still for a tick (BUG-593).
    let hitches: usize = all.iter().map(|t| t.2.hitches).sum();
    assert_eq!(hitches, 0, "a vehicle stops dead and drives on");
}

/// A building goes up against a vehicle that stands there: it is moved out of the way. It was
/// thrown there, a Stuart three and a half metres in one tick.
#[test]
fn bug594_a_building_founded_beside_a_vehicle() {
    for (x, z) in [(3.0, 0.0), (0.0, -2.5), (-1.5, 1.5), (0.0, 5.0)] {
        for role in [
            SquadRole::ScoutVehicle,
            SquadRole::LightTank,
            SquadRole::TankDestroyer,
        ] {
            let what = format!("{role:?} at {x}, {z}");
            let mut w = bare(None);
            let id = stand(&mut w, 0, role, (LOT.0 + x, LOT.1 + z), 0.4);
            steps(&mut w, 8);
            let r = put_post(&mut w, LOT, BuildingKind::Barracks);
            for _ in 0..4 * SIM_TICK_HZ {
                let was = (w.squads[&id].x, w.squads[&id].z);
                w.step();
                let step = gap(was, (w.squads[&id].x, w.squads[&id].z));
                assert!(step < 0.4, "{what}: thrown {step:.2} m");
            }
            let room = gap(LOT, (w.squads[&id].x, w.squads[&id].z)) - r;
            assert!(room > 1.85, "{what}: {room:.2} m off it");
        }
    }
}

/// A row of two posts and two hedges with a lane through its middle: a lane too narrow for a
/// hull is no way, and one that is wide enough is taken.
#[test]
fn bug594_a_lane_too_narrow_for_a_hull_is_no_way() {
    for (wide, fits) in [
        (1.0, false),
        (2.0, false),
        (3.2, false),
        (4.6, true),
        (6.0, true),
    ] {
        for shift in [0.0, 0.7, 1.3] {
            let what = format!("a lane of {wide} m, {shift}");
            let mut w = bare(None);
            let mid = LOT.0 + shift;
            for side in [-1.0, 1.0] {
                let r = building_obstacle_radius(BuildingKind::Barracks);
                let at = |x: f32| (mid + side * (0.5 * wide + x), LOT.1);
                put_post(&mut w, at(r), BuildingKind::Barracks);
                put_hedge(&mut w, at(2.0 * r - 1.0), at(2.0 * r + 15.0));
            }
            let id = stand(&mut w, 0, SquadRole::AssaultGun, (mid, LOT.1 - 14.0), 0.0);
            let to = (mid, LOT.1 + 14.0);
            let track = drive(&mut w, id, to, false, 60.0);
            let end = track[track.len() - 1];
            assert!(gap(end, to) < 1.0, "{what}: it ends at {end:?}");
            let over = track.iter().find(|p| p.1 > LOT.1).unwrap();
            assert_eq!((over.0 - mid).abs() < 3.0, fits, "{what}: over at {over:?}");
        }
    }
}

/// Behind a headquarters with a hedge at its back a vehicle gets on: its way there was pushed
/// out of the building's clearance into the hedge.
#[test]
fn bug594_the_way_between_a_building_and_a_hedge() {
    for room in [3.6, 4.2, 5.0] {
        for role in [
            SquadRole::Halftrack,
            SquadRole::ScoutVehicle,
            SquadRole::TankDestroyer,
        ] {
            let what = format!("{role:?}, {room} m of room");
            let mut w = bare(None);
            let r = put_post(&mut w, LOT, BuildingKind::Hq);
            let hedge = LOT.1 + r + room + 0.8;
            put_hedge(&mut w, (LOT.0 - 16.0, hedge), (LOT.0 + 16.0, hedge));
            let lane = LOT.1 + r + 0.5 * room;
            let id = stand(&mut w, 0, role, (LOT.0, lane), 0.0);
            let to = (LOT.0 + 15.0, LOT.1 - 8.0);
            let track = drive(&mut w, id, to, false, 60.0);
            let secs = track.len() as f32 * SIM_DT;
            let end = track[track.len() - 1];
            assert!(gap(end, to) < 1.5, "{what}: it ends at {end:?}");
            assert!(secs < 20.0, "{what}: {secs} s");
        }
    }
}

/// A spot no hull can stand on, beside a building: it drives as near as it gets, and stops.
#[test]
fn bug594_a_spot_beside_a_building() {
    for off in [-2.0, 0.3, 1.2] {
        for role in [
            SquadRole::Halftrack,
            SquadRole::ScoutVehicle,
            SquadRole::TankDestroyer,
        ] {
            let what = format!("{role:?}, {off} m off");
            let mut w = bare(None);
            let r = put_post(&mut w, LOT, BuildingKind::Barracks);
            let id = stand(&mut w, 0, role, (LOT.0 + 3.0, LOT.1 - 20.0), 0.0);
            let to = (LOT.0, LOT.1 - r - off);
            let track = drive(&mut w, id, to, false, 60.0);
            let secs = track.len() as f32 * SIM_DT;
            let end = track[track.len() - 1];
            assert!(gap(end, to) < 6.0, "{what}: it ends at {end:?}");
            assert!(secs < 12.0, "{what}: {secs} s");
        }
    }
}

/// An order to back to a spot, or to attack-move there, is over when the vehicle gets no nearer
/// to it because another one stands there and will not budge: it set out again every two
/// seconds.
#[test]
fn bug594_a_spot_that_is_taken() {
    for attacks in [false, true] {
        let mut w = bare(None);
        let other = stand(&mut w, 0, SquadRole::TankDestroyer, LOT, 0.0);
        let at = (LOT.0, LOT.1 + 14.0);
        let id = stand(&mut w, 0, SquadRole::Halftrack, at, 0.0);
        let (squad_id, (x, z)) = (id, LOT);
        let order = if attacks {
            SimCommand::AttackMove { squad_id, x, z }
        } else {
            SimCommand::ReverseMove { squad_id, x, z }
        };
        w.apply_commands(0, &[order]);
        for tick in 0..20 * SIM_TICK_HZ {
            let other = w.squads.get_mut(&other).unwrap();
            (other.x, other.z) = LOT;
            w.step();
            let sq = &w.squads[&id];
            let over = sq.order == OrderKind::None && sq.target_pos.is_none();
            assert!(over || tick < 12 * SIM_TICK_HZ, "attacks: {attacks}");
        }
    }
}

/// A route bent round two clearances that overlap is done: it got corners to and fro between
/// them, two dozen a second.
#[test]
fn bug594_a_route_is_bent_once() {
    let mut w = bare(None);
    let id = stand(&mut w, 0, SquadRole::Halftrack, (LOT.0, LOT.1 - 20.0), 0.0);
    let size = (w.playable_width, w.playable_height);
    for apart in 0..24 {
        for shift in 0..12 {
            let (apart, shift) = (0.5 * apart as f32, 0.7 * shift as f32 - 4.0);
            let rings = [
                (LOT.0 + shift - 0.5 * apart, LOT.1, 3.8),
                (LOT.0 + shift + 0.5 * apart, LOT.1 + 0.6 * shift, 4.2),
            ];
            let mut sq = w.squads[&id].clone();
            sq.waypoints = vec![(LOT.0, LOT.1 + 20.0)];
            sq.target_pos = sq.waypoints.first().copied();
            let solid = Solid {
                discs: rings.to_vec(),
                houses: Vec::new(),
            };
            let bend = |sq: &mut Squad| route_round(sq, &w.nav, &rings, &solid, size, false);
            bend(&mut sq);
            bend(&mut sq);
            let way = sq.waypoints.clone();
            assert!(
                !bend(&mut sq),
                "{rings:?}: {way:?}, then {:?}",
                sq.waypoints
            );
            assert!(way.len() <= 6, "{rings:?}: {way:?}");
        }
    }
}

/// A corner in the clearance of a building with a hedge right behind it stays where it is, or
/// goes to the nearest spot a hull can stand on: it was pushed into the hedge.
#[test]
fn bug594_a_corner_is_not_pushed_into_a_hedge() {
    let mut w = bare(None);
    let r = put_post(&mut w, LOT, BuildingKind::Hq);
    let hedge = LOT.0 + 7.0;
    put_hedge(&mut w, (hedge, LOT.1 - 6.0), (hedge, LOT.1 + 6.0));
    let lane = LOT.0 + r + 0.9;
    let id = stand(&mut w, 0, SquadRole::Halftrack, (lane, LOT.1 - 14.0), 0.0);
    let (rings, size) = ([(LOT.0, LOT.1, r)], (w.playable_width, w.playable_height));
    let solid = Solid {
        discs: rings.to_vec(),
        houses: Vec::new(),
    };
    for must in [false, true] {
        let mut sq = w.squads[&id].clone();
        sq.waypoints = vec![(lane, LOT.1), (lane, LOT.1 + 14.0)];
        sq.target_pos = sq.waypoints.first().copied();
        let moved = route_round(&mut sq, &w.nav, &rings, &solid, size, must);
        let (way, agent) = (&sq.waypoints, sq.nav_agent());
        let shut = way
            .iter()
            .find(|p| w.nav.is_blocked_world_for(p.0, p.1, agent));
        assert_eq!((moved, shut), (must, None), "must {must}: {way:?}");
        assert!(!must || solid.room(way[0]) > 1.88, "{way:?}");
    }
}

/// A vehicle that gets a fresh way every tick and drives none of them stops in the end; men,
/// and a hull that turns on the spot, are left alone.
#[test]
fn bug594_who_gets_nowhere_stops() {
    use crate::movement::travel_progress::{guard_travel_progress, DWELL_TICKS, GuardAction};
    let stops = |role: SquadRole, pivots: bool| {
        let mut w = bare(None);
        let id = stand(&mut w, 0, role, LOT, 0.0);
        let mut sq = w.squads[&id].clone();
        sq.hull_pivoting = pivots;
        (0..4 * DWELL_TICKS).find(|&t| {
            let aside = if t % 2 == 0 { 9.0 } else { -9.0 };
            sq.waypoints = vec![(LOT.0 + aside, LOT.1 + 9.0), (LOT.0, LOT.1 + 40.0)];
            sq.target_pos = sq.waypoints.first().copied();
            guard_travel_progress(&mut sq, &w.nav) == GuardAction::GaveUp
        })
    };
    assert_eq!(stops(SquadRole::Halftrack, false), Some(DWELL_TICKS));
    assert_eq!(stops(SquadRole::LineInfantry, false), None);
    assert_eq!(stops(SquadRole::TankDestroyer, true), None);
}

/// A car with a wall at its tail, or along its side, that is told to back away turns round
/// first and gets there: it scraped along the wall until its order was dropped.
#[test]
fn bug596_a_car_backs_away_from_a_wall() {
    use std::f32::consts::{FRAC_PI_2, PI};
    for role in [SquadRole::ScoutVehicle, SquadRole::Halftrack] {
        for yaw in [0.0, 0.4, FRAC_PI_2, PI, -FRAC_PI_2, -0.4] {
            for aside in [-8.0, 0.0, 8.0] {
                let what = format!("{role:?} at {yaw}, {aside} m aside");
                let mut w = bare(None);
                let hedge = LOT.1 - 3.4;
                put_hedge(&mut w, (LOT.0 - 16.0, hedge), (LOT.0 + 16.0, hedge));
                let id = stand(&mut w, 0, role, LOT, yaw);
                let to = (LOT.0 + aside, LOT.1 + 14.0);
                let track = drive(&mut w, id, to, true, 60.0);
                let secs = track.len() as f32 * SIM_DT;
                let end = track[track.len() - 1];
                assert!(gap(end, to) < 1.5, "{what}: it ends at {end:?}");
                assert!(secs < 20.0, "{what}: {secs} s");
            }
        }
    }
}

/// A car told to back to a spot beside it gets there: it circled it.
#[test]
fn bug596_a_car_backs_to_a_spot_beside_it() {
    for role in [SquadRole::ScoutVehicle, SquadRole::Halftrack] {
        for (x, z) in [(3.0, 0.0), (-3.0, 1.0), (4.0, -2.0), (2.0, 3.0)] {
            let what = format!("{role:?}, ({x}, {z})");
            let mut w = bare(None);
            let id = stand(&mut w, 0, role, LOT, 0.0);
            let to = (LOT.0 + x, LOT.1 + z);
            let track = drive(&mut w, id, to, true, 60.0);
            let secs = track.len() as f32 * SIM_DT;
            let end = track[track.len() - 1];
            assert!(gap(end, to) < 2.6, "{what}: it ends at {end:?}");
            assert!(secs < 14.0, "{what}: {secs} s");
        }
    }
}

/// A tank keeps the gear it has set out in: when its way led round the end of a hedge, the spot
/// behind the hedge lay behind it before it was there, and it turned round to back the rest.
/// And it backs only on a way that begins behind it.
#[test]
fn bug597_a_vehicle_keeps_its_gear() {
    use std::f32::consts::{FRAC_PI_2, PI};
    // A hedge on its left that ends so far ahead, and the spot straight across it.
    let beside = |ahead: f32, across: f32, half: f32| {
        let hedge = (
            (0.5 * (ahead - 20.0), across),
            0.5 * (ahead + 20.0),
            half,
            0.0,
        );
        (hedge, FRAC_PI_2, 2.0 * across)
    };
    for (((x, z), long, half, slant), nose, off) in [
        beside(10.0, 6.0, 0.8),
        beside(14.0, 5.0, 0.8),
        beside(18.0, 8.0, 0.8),
        beside(6.0, 3.0, 2.0),
        // One that slants across its back.
        (((-3.0, 4.8), 10.0, 0.8, -0.5), PI, 11.6),
        (((3.0, 6.8), 10.0, 0.8, 0.5), PI, 13.6),
    ] {
        let what = format!("a hedge at ({x}, {z}), {long} by {half} m, {slant}");
        let mut w = bare(None);
        let (hx, hz) = (LOT.0 + x, LOT.1 + z);
        w.nav.set_obstacle_rect(hx, hz, long, half, slant, true);
        let id = stand(&mut w, 0, SquadRole::TankDestroyer, LOT, nose);
        let to = (LOT.0, LOT.1 + off);
        send(&mut w, id, to, false);
        let (mut turned, mut yaw) = (0.0f32, nose);
        for _ in 0..60 * SIM_TICK_HZ {
            w.step();
            let sq = &w.squads[&id];
            assert!(
                !vehicles::vehicle_facing::drives_reversed(sq),
                "{what}: it backs at {:?}",
                (sq.x, sq.z)
            );
            turned += wrap_angle(sq.facing_yaw - yaw).abs();
            yaw = sq.facing_yaw;
        }
        let sq = &w.squads[&id];
        assert!(gap((sq.x, sq.z), to) < 1.0, "{what}: {:?}", (sq.x, sq.z));
        assert!(turned < 6.0, "{what}: it turned by {turned}");
    }
}

/// A tank sent to a spot it cannot come round to at its pace slows down, and what it still
/// misses it by is good enough: it turned right round for the last metre.
#[test]
fn bug603_a_tank_does_not_turn_round_for_the_last_metre() {
    let far = [
        (3.0, 8.0),
        (-4.0, 6.0),
        (2.0, 5.0),
        (5.0, 9.0),
        (10.0, 10.0),
    ];
    for role in [
        SquadRole::AssaultGun,
        SquadRole::LightTank,
        SquadRole::TankDestroyer,
    ] {
        for (x, z) in [(-3.0, 3.0), (1.5, 2.0)].into_iter().chain(far) {
            let what = format!("{role:?} to {x}, {z}");
            let mut w = bare(None);
            let id = stand(&mut w, 0, role, (LOT.0, -40.0), 0.0);
            send(&mut w, id, (LOT.0, 60.0), false);
            steps(&mut w, 40);
            let sq = &w.squads[&id];
            let to = (sq.x + x, sq.z + z);
            send(&mut w, id, to, false);
            let (mut turned, mut yaw) = (0.0, 0.0f32);
            for _ in 0..12 * SIM_TICK_HZ {
                w.step();
                let sq = &w.squads[&id];
                turned += wrap_angle(sq.facing_yaw - yaw).abs();
                yaw = sq.facing_yaw;
            }
            let sq = &w.squads[&id];
            assert!(sq.target_pos.is_none(), "{what}: {sq:?}");
            assert!(turned < 1.7, "{what}: it turned by {turned}");
            // Two spots are too near for a tank at full speed.
            let off = gap((sq.x, sq.z), to);
            let near = if z > 4.0 { 1.0 } else { 2.6 };
            assert!(off < near, "{what}: {off} m off");
        }
    }
    // One that stands goes to a spot as near as that.
    let mut w = bare(None);
    let id = stand(&mut w, 0, SquadRole::LightTank, LOT, 0.0);
    let track = drive(&mut w, id, (LOT.0 + 2.0, LOT.1), false, 20.0);
    let end = track[track.len() - 1];
    assert!(gap(end, (LOT.0 + 2.0, LOT.1)) < 0.7, "{end:?}");
}

/// A tank brakes for a corner of its way at which it has to turn on the spot. It came there at
/// full speed, stood four metres past it, and turned round to go back.
#[test]
fn bug603_a_tank_brakes_for_a_sharp_corner() {
    for role in [
        SquadRole::AssaultGun,
        SquadRole::LightTank,
        SquadRole::TankDestroyer,
    ] {
        // The next leg goes on for so far, back and to the side.
        for (x, z) in [(1.0, -2.0), (-1.5, -1.0), (9.0, -9.0), (-20.0, -4.0)] {
            let what = format!("{role:?}, then {x}, {z}");
            let mut w = bare(None);
            let corner = (LOT.0, LOT.1 + 10.0);
            let id = stand(&mut w, 0, role, (LOT.0, -24.0), 0.0);
            send(&mut w, id, corner, false);
            let to = (corner.0 + x, corner.1 + z);
            w.squads.get_mut(&id).unwrap().waypoints = vec![corner, to];
            for _ in 0..30 * SIM_TICK_HZ {
                w.step();
                let past = w.squads[&id].z - corner.1;
                assert!(past < 0.5, "{what}: {past} m past the corner");
            }
            let sq = &w.squads[&id];
            assert!(sq.target_pos.is_none(), "{what}: {sq:?}");
            assert!(gap((sq.x, sq.z), to) < 2.5, "{what}: {:?}", (sq.x, sq.z));
        }
    }
}

/// A car looks along its curve before it drives it: beside a hedge it turned right into it, and
/// scraped along until it was round.
#[test]
fn bug603_a_car_looks_along_its_curve() {
    for off in [5.0, 7.0, 9.0] {
        for side in [-1.0, 1.0] {
            let what = format!("a hedge {off} m off, side {side}");
            let mut w = bare(None);
            let x = LOT.0 + side * off;
            put_hedge(&mut w, (x, LOT.1 - 16.0), (x, LOT.1 + 16.0));
            let id = stand(&mut w, 0, SquadRole::ScoutVehicle, LOT, 0.0);
            let to = (LOT.0 + side, LOT.1 - 26.0);
            let track = drive(&mut w, id, to, false, 60.0);
            let secs = track.len() as f32 * SIM_DT;
            let end = track[track.len() - 1];
            assert!(gap(end, to) < 1.0, "{what}: {end:?}");
            assert!(secs < 10.5, "{what}: {secs} s");
        }
    }
}

/// BUG-593: a vehicle changes its pace and its direction no faster than its engine, its brakes
/// and its tracks can. A tank at full speed stood from one tick to the next to turn on the
/// spot, one told to stop where it was, and one told to back went from 6 m/s forward to 5 m/s
/// back.
#[test]
fn bug593_a_vehicle_brakes_before_it_turns() {
    use SquadRole::{AssaultGun, Halftrack, LightTank, ScoutVehicle, TankDestroyer};
    // To the side, right round, tail first, a little way behind it, and nowhere.
    let ways = [
        (Some((30.0, 0.0)), false),
        (Some((0.0, -40.0)), false),
        (Some((0.0, -40.0)), true),
        (Some((1.0, -9.0)), false),
        (None, false),
    ];
    for role in [
        ScoutVehicle,
        Halftrack,
        AssaultGun,
        LightTank,
        TankDestroyer,
    ] {
        for (way, back) in ways {
            let mut w = bare(None);
            let id = stand(&mut w, 0, role, (LOT.0, -40.0), 0.0);
            send(&mut w, id, (LOT.0, 60.0), false);
            steps(&mut w, 32);
            let sq = &w.squads[&id];
            let at = (sq.x, sq.z);
            let (most, brakes) = (sq.cur_speed, sq.acceleration.max(sq.deceleration));
            let turns = sq.rotation_rate_rad;
            assert!(most > 3.0, "{role:?} drives at {most} m/s");
            match way {
                Some(way) => send(&mut w, id, (at.0 + way.0, at.1 + way.1), back),
                None => w.apply_commands(0, &[SimCommand::Stop { squad_id: id }]),
            }
            let (mut was, mut last) = (at, (0.0f32, most));
            for k in 0..20 * SIM_TICK_HZ {
                w.step();
                let sq = &w.squads[&id];
                let v = ((sq.x - was.0) / SIM_DT, (sq.z - was.1) / SIM_DT);
                let could = (brakes + last.0.phypot(last.1) * turns) * SIM_DT + 1.0;
                assert!(
                    gap(v, last) <= could,
                    "{role:?} {way:?} {back}: tick {k}, from {last:?} to {v:?} m/s"
                );
                (was, last) = ((sq.x, sq.z), v);
            }
            assert_eq!(last, (0.0, 0.0), "{role:?} {way:?} {back}: it stands");
        }
    }
}

/// A tank that turns on the spot beside a house stays where it is, and leaves the house whole:
/// it was drawn round the house at 2.4 m/s and took 30 points off it each time.
#[test]
fn bug599_a_tank_turns_beside_a_house() {
    let mut w = bare(None);
    w.world_buildings.push(WorldBuilding {
        id: 50,
        entity_id: 50,
        x: LOT.0,
        z: LOT.1,
        radius: 6.4,
        hp: 1000.0,
        max_hp: 1000.0,
        half_w: 5.0,
        half_d: 4.0,
        ..Default::default()
    });
    w.bake_house_nav();
    let id = stand(&mut w, 0, SquadRole::TankDestroyer, LOT, 0.0);
    let long = w.vehicle_hull_half(&w.squads[&id]).1;
    // Its bow a metre and a half before the wall; and beside a corner of the house, over which
    // it swings its bow.
    let corner = (LOT.0 + 6.05, LOT.1 - 4.85);
    for (at, yaw, to) in [
        (
            (LOT.0 + 1.0, LOT.1 - 5.5 - long),
            0.0,
            (LOT.0 + 6.0, LOT.1 - 45.0),
        ),
        (corner, 0.67, (corner.0 - 29.0, corner.1 - 27.0)),
    ] {
        set_down(&mut w, id, at, yaw);
        send(&mut w, id, to, false);
        let mut swung = 0;
        for _ in 0..10 * SIM_TICK_HZ {
            w.step();
            let sq = &w.squads[&id];
            if sq.hull_pivoting {
                swung += 1;
                let off = gap((sq.x, sq.z), at);
                assert!(off < 0.05, "it is {off:.2} m from where it stood");
                assert_eq!(w.world_buildings[0].hp, 1000.0);
            }
        }
        assert!(swung > 20, "{swung} ticks");
    }
}

/// An army of OKW with money, and a yard its truck cannot get into round `at`, `half` metres
/// wide each way.
fn shut_yard(at: (f32, f32), half: f32) -> SimWorld {
    let mut w = world(Faction::Okw, Faction::Soviet);
    for (dx, dz) in [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)] {
        let (side, long) = ((dx * half, dz * half), half + 1.0);
        let end = |k: f32| (at.0 + side.0 - k * dz * long, at.1 + side.1 + k * dx * long);
        put_hedge(&mut w, end(-1.0), end(1.0));
    }
    w
}

/// Orders a supply truck to `(x, z)`; the building it is to become.
fn call_truck(w: &mut SimWorld, (x, z): (f32, f32)) -> Option<SquadId> {
    let kind = BuildingKind::Barracks;
    let was: std::collections::BTreeSet<SquadId> = w.squads.keys().copied().collect();
    w.apply_commands(0, &[SimCommand::BuildStructure { kind, x, z }]);
    if !w.sws_dispatch_pending(0, kind) {
        return None;
    }
    // The headquarters makes the truck first.
    (0..20 * SIM_TICK_HZ).find_map(|_| {
        w.step();
        w.squads.keys().copied().find(|id| !was.contains(id))
    })
}

/// Where the headquarters stands that a truck has become after `secs`.
fn unpacked(w: &mut SimWorld, secs: u32) -> Option<(f32, f32)> {
    let there = |w: &SimWorld| {
        let of = |b: &&Building| b.owner == 0 && b.kind == BuildingKind::Barracks;
        w.buildings.iter().find(of).map(|b| (b.x, b.z))
    };
    (0..secs * SIM_TICK_HZ).find_map(|_| {
        w.step();
        there(w)
    })
}

/// A truck drives on and sets up beside a site no truck gets to; where
/// there is none to be had, nothing is paid.
#[test]
fn bug595_a_supply_truck_goes_where_it_can() {
    let mut w = world(Faction::Okw, Faction::Soviet);
    let hq = (w.players[0].hq_x, w.players[0].hq_z);
    let site = (hq.0 + 26.0, hq.1 + 16.0);
    let truck = call_truck(&mut w, site).expect("a truck");
    // PT-07: like every half-track it drives on from the edge of the map behind its base.
    assert!(w.is_entering_battlefield(&w.squads[&truck]));
    assert_eq!(unpacked(&mut w, 60), Some(site));

    // A yard round the site, and room beside it.
    let mut w = shut_yard(site, 5.0);
    assert!(call_truck(&mut w, site).is_some());
    let at = unpacked(&mut w, 60).expect("a headquarters");
    assert!((4.0..=15.0).contains(&gap(at, site)), "it stands at {at:?}");

    // One too wide to go beside it.
    let site = (hq.0 + 46.0, hq.1);
    let mut w = shut_yard(site, 23.0);
    let purse = w.players[0].resources.manpower;
    assert_eq!(call_truck(&mut w, site), None);
    assert_eq!(w.players[0].resources.manpower, purse);
    assert!(!w.sws_dispatch_pending(0, BuildingKind::Barracks));
}

/// The site of a truck on its way is walled off: it sets up somewhere else.
#[test]
fn bug595_a_supply_truck_whose_site_is_shut_off() {
    let mut w = world(Faction::Okw, Faction::Soviet);
    let hq = (w.players[0].hq_x, w.players[0].hq_z);
    let site = (hq.0 + 32.0, hq.1 + 16.0);
    call_truck(&mut w, site).expect("a truck");
    steps(&mut w, 16);
    let half = 5.0;
    for (dx, dz) in [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)] {
        let (side, long) = ((dx * half, dz * half), half + 1.0);
        let end = |k: f32| {
            (
                site.0 + side.0 - k * dz * long,
                site.1 + side.1 + k * dx * long,
            )
        };
        put_hedge(&mut w, end(-1.0), end(1.0));
    }
    let at = unpacked(&mut w, 60).expect("a headquarters");
    assert!((4.0..=30.0).contains(&gap(at, site)), "it stands at {at:?}");
}

/// The four trucks that stood at their base to the end of the match.
#[test]
fn live_bug595_every_supply_truck_arrives() {
    let Some(lv) = combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let five = [
        Faction::Soviet,
        Faction::Wehrmacht,
        Faction::UsForces,
        Faction::Okw,
        Faction::British,
    ];
    for (map, site) in [
        ("8p_coh2_thesteppes_frontline", (-113.4, -164.2)),
        ("8p_coh2_thesteppes_frontline", (-94.4, -146.3)),
        ("8p_redball_express", (-208.8, 127.1)),
        ("8p_redball_express", (-222.8, 127.1)),
    ] {
        let mut w = live_world(&lv, map, 42, |i| five[(3 + i * 2 + i / 5) % 5]);
        let near = |p: &&PlayerState| gap((p.hq_x, p.hq_z), site) < 60.0;
        let mut okw = w.players.iter().filter(|p| p.faction == Faction::Okw);
        let pid = okw.find(near).expect("its base").id;
        // Its army holds the ground about, as it did then.
        let team = w.players[pid as usize].team;
        for p in &mut w.points {
            if gap((p.x, p.z), site) < 250.0 {
                p.owner_team = Some(team);
            }
        }
        steps(&mut w, 1);
        let p = &mut w.players[pid as usize].resources;
        (p.manpower, p.fuel) = (5000.0, 5000.0);
        let (kind, (x, z)) = (BuildingKind::SupportDepot, site);
        w.apply_commands(pid, &[SimCommand::BuildStructure { kind, x, z }]);
        let up = |w: &SimWorld| w.buildings.iter().any(|b| b.owner == pid && b.kind == kind);
        let secs = (0..60 * SIM_TICK_HZ).position(|_| {
            w.step();
            up(&w)
        });
        assert!(
            secs.is_some(),
            "{map}: no headquarters at {site:?} after a minute"
        );
    }
}
