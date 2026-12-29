//! Milestone 85 gates: every man finds his way to his squad (BUG-563 to BUG-584, 589 to 591),
//! among random walls, battle wrecks, flags, base structures and houses, and in the corners where
//! men hung; squads come out of houses and vehicles on their feet (BUG-588) and keep their places
//! round a tank they mend (BUG-592); vehicles roll to a stop (BUG-585), and men let them by and
//! walk round them (BUG-586, 587).
use poz2_map::portable_math::PortableMath;
use crate::movement::infantry_gait_tests::{gap, go, live_world, men, set_down, stand, steps, world};
use crate::*;
use crate::garrison::house_footprints::HouseBox;
use crate::vehicles::tank_hulls::{Hull, SOLDIER_HULL_CLEARANCE_M};
use crate::pathing::{FOOT_WALL_PAD_M, FootWall, NavAgent};

/// Random numbers that are the same every time (splitmix64).
pub(crate) struct Dice(pub u64);

impl Dice {
    pub(crate) fn between(&mut self, lo: f32, hi: f32) -> f32 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        let unit = ((z ^ (z >> 31)) >> 40) as f32 / (1u32 << 24) as f32;
        lo + (hi - lo) * unit
    }

    /// One of `0..n`.
    pub(crate) fn of(&mut self, n: usize) -> usize {
        (self.between(0.0, n as f32) as usize).min(n - 1)
    }

    pub(crate) fn spot(&mut self, reach: f32) -> (f32, f32) {
        (self.between(-reach, reach), self.between(-reach, reach))
    }
}

/// What stands between the men and their squad, as it is: no grid.
pub(crate) struct Yard {
    walls: Vec<FootWall>,
    hulls: Vec<Hull>,
    discs: Vec<(f32, f32, f32)>,
    houses: Vec<HouseBox>,
}

/// The ground looked at reaches this far (m) from the origin ...
const YARD_M: f32 = 26.0;
/// ... in squares of this side (m).
const YARD_CELL_M: f32 = 0.25;

impl Yard {
    pub(crate) fn of(w: &SimWorld, walls: Vec<FootWall>) -> Self {
        let mut houses: Vec<HouseBox> = w.world_buildings.iter().map(HouseBox::of).collect();
        for h in &mut houses {
            // A house puts a man that much farther out than it lets him come.
            h.half = (h.half.0 + 0.05, h.half.1 + 0.05);
        }
        Self {
            walls,
            hulls: w.m84_wreck_hulls_near(0.0, 0.0, 60.0),
            discs: w.structure_footprints(),
            houses,
        }
    }

    /// A man can stand at `p` with `room` metres to spare on every side.
    pub(crate) fn open(&self, w: &SimWorld, p: (f32, f32), room: f32) -> bool {
        let ground = |(x, z)| {
            !soldier_nav_blocked_for(&w.nav, &self.discs, x, z, NavAgent::Infantry)
                || w.nav.foot_wall_at(x, z).is_some()
        };
        let wide = |h: &HouseBox| {
            let mut h = *h;
            h.half = (h.half.0 + room, h.half.1 + room);
            h
        };
        !self
            .walls
            .iter()
            .any(|w| w.contains(p.0, p.1, FOOT_WALL_PAD_M + room))
            && !self
                .hulls
                .iter()
                .any(|h| h.clips(p.0, p.1, SOLDIER_HULL_CLEARANCE_M + room))
            && !self
                .discs
                .iter()
                .any(|d| gap(p, (d.0, d.1)) < d.2 + STRUCTURE_MODEL_CLEARANCE + room)
            && !self.houses.iter().any(|h| wide(h).holds(p))
            && [
                (0.0, 0.0),
                (room, 0.0),
                (-room, 0.0),
                (0.0, room),
                (0.0, -room),
            ]
            .into_iter()
            .all(|o| ground((p.0 + o.0, p.1 + o.1)))
    }

    /// How long the shortest way with `room` to spare is from every spot of the yard to `home`,
    /// square by square; `f32::MAX` where there is none.
    pub(crate) fn ways(&self, w: &SimWorld, home: (f32, f32), room: f32) -> Ways {
        let n = (2.0 * YARD_M / YARD_CELL_M) as usize;
        let at = |k: usize| {
            let c = |k: usize| (k as f32 + 0.5) * YARD_CELL_M - YARD_M;
            (c(k % n), c(k / n))
        };
        let open: Vec<bool> = (0..n * n).map(|k| self.open(w, at(k), room)).collect();
        let mut ways = Ways {
            n,
            left: vec![f32::MAX; n * n],
        };
        let Some(start) = ways.square(home) else {
            return ways;
        };
        ways.left[start] = 0.0;
        // Dijkstra in steps of a centimetre.
        let mut heap = std::collections::BinaryHeap::from([(std::cmp::Reverse(0u32), start)]);
        while let Some((std::cmp::Reverse(cm), k)) = heap.pop() {
            if cm as f32 * 0.01 > ways.left[k] + 0.02 {
                continue;
            }
            let (i, j) = (k % n, k / n);
            for (di, dj) in (-1i32..=1).flat_map(|a| (-1i32..=1).map(move |b| (a, b))) {
                let (x, z) = (i as i32 + di, j as i32 + dj);
                if (di, dj) == (0, 0) || !(0..n as i32).contains(&x) || !(0..n as i32).contains(&z)
                {
                    continue;
                }
                let to = z as usize * n + x as usize;
                let far = cm as f32 * 0.01 + YARD_CELL_M * (di as f32).phypot(dj as f32);
                if open[to] && far + 0.02 < ways.left[to] {
                    ways.left[to] = far;
                    heap.push((std::cmp::Reverse((far * 100.0) as u32), to));
                }
            }
        }
        ways
    }
}

pub(crate) struct Ways {
    n: usize,
    left: Vec<f32>,
}

impl Ways {
    fn square(&self, p: (f32, f32)) -> Option<usize> {
        let c = |v: f32| ((v + YARD_M) / YARD_CELL_M).floor();
        let (i, j) = (c(p.0), c(p.1));
        let inside = |v: f32| (0.0..self.n as f32).contains(&v);
        (inside(i) && inside(j)).then(|| j as usize * self.n + i as usize)
    }

    /// The length (m) of the way home from `p`, or from half a metre beside it: a man may stand
    /// closer to a wall than the middle of his square.
    pub(crate) fn from(&self, p: (f32, f32)) -> Option<f32> {
        let beside = (0..9).map(|k| {
            let o = |k: usize| (k as f32 - 1.0) * 0.4;
            (p.0 + o(k % 3), p.1 + o(k / 3))
        });
        let left = beside.filter_map(|p| Some(self.left[self.square(p)?]));
        left.min_by(f32::total_cmp).filter(|&d| d < f32::MAX)
    }
}

/// A world with a few things of every kind strewn over 20 by 20 metres round the origin.
pub(crate) fn strewn(seed: u64) -> (SimWorld, Yard, Dice) {
    use std::f32::consts::PI;
    let mut dice = Dice(seed.wrapping_mul(0x2545_f491_4f6c_dd1d));
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let reach = 10.0;
    let tilt = [0.0, dice.between(0.0, PI)][dice.of(2)];
    let walls: Vec<FootWall> = (0..1 + dice.of(5))
        .map(|k| {
            let (x, z) = dice.spot(reach);
            let yaw = tilt + dice.of(4) as f32 * PI / 2.0;
            let long = dice.of(3) > 0;
            FootWall {
                entity_id: 100 + k as u32,
                x,
                z,
                tangent_x: yaw.pcos(),
                tangent_z: yaw.psin(),
                half_len: if long {
                    dice.between(1.0, 6.0)
                } else {
                    dice.between(0.2, 1.4)
                },
                half_depth: dice.between(0.08, 0.7),
                vaultable: false,
                breakable: false,
            }
        })
        .collect();
    w.nav.set_foot_walls(walls.clone());
    for k in 0..dice.of(4) {
        let (x, z) = dice.spot(reach);
        w.wrecks.push(TankWreck {
            id: 7_000 + k as u32,
            faction: Faction::Wehrmacht,
            role: SquadRole::TankDestroyer,
            display_name: "Panther".into(),
            x,
            z,
            yaw: dice.between(-PI, PI),
            retail_squad: "panther_squad_mp".into(),
        });
    }
    // The map's own flag among them, or out of the way.
    let flag = w.points[0].clone();
    w.points.clear();
    for k in 0..dice.of(3) {
        let (x, z) = dice.spot(reach);
        let id = flag.id + k as PointId;
        w.points.push(CapturePoint {
            id,
            x,
            z,
            ..flag.clone()
        });
    }
    if dice.of(4) == 0 {
        let mut post = w.buildings.iter().find(|b| b.owner == 0).unwrap().clone();
        (post.id, (post.x, post.z)) = (900, dice.spot(reach));
        post.kind = BuildingKind::Barracks;
        let r = building_obstacle_radius(post.kind);
        w.nav.set_obstacle_disc(post.x, post.z, r, true);
        w.buildings.push(post);
    }
    for k in 0..dice.of(3) {
        let (x, z) = dice.spot(reach);
        let id = 50 + k as u32;
        w.world_buildings.push(WorldBuilding {
            id,
            entity_id: id,
            x,
            z,
            radius: 5.0,
            hp: 1000.0,
            max_hp: 1000.0,
            num_slots: 12,
            num_squad_slots: 1,
            half_w: dice.between(1.5, 5.0),
            half_d: dice.between(1.5, 3.5),
            footprint_yaw: tilt + dice.of(4) as f32 * PI / 2.0,
            ..Default::default()
        });
    }
    // A tree, a boulder: cells nobody walks on.
    for _ in 0..dice.of(3) {
        let ((x, z), r) = (dice.spot(reach), dice.between(0.6, 2.5));
        w.nav.set_obstacle_disc(x, z, r, true);
    }
    w.bake_house_nav();
    let yard = Yard::of(&w, walls);
    (w, yard, dice)
}

/// How one man got to his squad.
#[derive(Debug, Clone)]
pub(crate) struct Walk {
    pub man: usize,
    pub from: (f32, f32),
    pub to: (f32, f32),
    /// Where he stood at the end, and how far it was from there to his squad.
    pub stands: (f32, f32),
    pub left: Option<f32>,
    /// The shortest way there was (m), and the one he took.
    pub shortest: f32,
    pub walked: f32,
    /// He turned on his heel this often, and stood about this long (ticks) on the way.
    pub turns: u32,
    pub idle: u32,
}

/// Four men are scattered over the yard, their squad stands in it: how each of them gets there.
pub(crate) fn walks_home(seed: u64) -> Vec<Walk> {
    let (mut w, yard, mut dice) = strewn(seed);
    let find = |dice: &mut Dice, ok: &dyn Fn((f32, f32)) -> bool| {
        (0..200).map(|_| dice.spot(13.0)).find(|p| ok(*p))
    };
    let Some(home) = find(&mut dice, &|p| yard.open(&w, p, 1.4)) else {
        return Vec::new();
    };
    // With a hand's breadth to spare he has to find it.
    let ways = yard.ways(&w, home, 0.15);
    let id = stand(&mut w, 1, SquadRole::LineInfantry, home, 0.0);
    steps(&mut w, 2);
    let n = w.squads[&id].models as usize;
    let mut walks = Vec::new();
    for i in 0..n {
        let Some(at) = find(&mut dice, &|p| {
            (5.0..20.0).contains(&gap(p, home)) && yard.open(&w, p, 0.05)
        }) else {
            continue;
        };
        let sq = w.squads.get_mut(&id).unwrap();
        sq.slot_offsets[i] = (at.0 - home.0, at.1 - home.1);
        sq.gait.steps[i] = (0.0, 0.0);
        if let Some(shortest) = ways.from(at) {
            walks.push(Walk {
                man: i,
                from: at,
                to: home,
                stands: at,
                left: None,
                shortest,
                walked: 0.0,
                turns: 0,
                idle: 0,
            });
        }
    }
    let mut last = vec![(0.0f32, 0.0f32); n];
    for _ in 0..40 * SIM_TICK_HZ {
        w.step();
        let sq = &w.squads[&id];
        assert!(gap((sq.x, sq.z), home) < 0.1, "seed {seed}: the squad left");
        for walk in &mut walks {
            let o = sq.slot_offsets[walk.man];
            let now = (sq.x + o.0, sq.z + o.1);
            let step = (now.0 - walk.stands.0, now.1 - walk.stands.1);
            let was = last[walk.man];
            let (a, b) = (step.0.phypot(step.1), was.0.phypot(was.1));
            walk.walked += a;
            if a > 0.06 && b > 0.06 && step.0 * was.0 + step.1 * was.1 < -0.5 * a * b {
                walk.turns += 1;
            }
            if a < 0.03 && gap(now, home) > 5.0 {
                walk.idle += 1;
            }
            last[walk.man] = step;
            walk.stands = now;
        }
    }
    let near = yard.ways(&w, home, 0.0);
    for walk in &mut walks {
        walk.left = near.from(walk.stands);
    }
    walks
}

/// What is wrong with a man's way home, if anything.
fn astray(walk: &Walk) -> Option<&'static str> {
    if walk.left.is_none_or(|left| left >= 6.0) {
        Some("never got there")
    } else if walk.turns > 2 {
        Some("went to and fro")
    } else if walk.idle > 16 {
        Some("stood about")
    } else {
        (walk.walked > 1.6 * walk.shortest + 6.0).then_some("went a long way round")
    }
}

/// In each of these yards every man who has a way home takes it.
fn all_get_home(seeds: &[u64]) {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    let (next, walks, bad) = (
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        Mutex::new(Vec::new()),
    );
    let run = || {
        while let Some(&seed) = seeds.get(next.fetch_add(1, Relaxed)) {
            for walk in walks_home(seed) {
                walks.fetch_add(1, Relaxed);
                if let Some(what) = astray(&walk) {
                    let (from, to, at) = (walk.from, walk.to, walk.stands);
                    let line = format!("yard {seed}: a man {what}, {from:?} to {to:?}, at {at:?}");
                    bad.lock().unwrap().push(line);
                }
            }
        }
    };
    std::thread::scope(|s| {
        for _ in 0..12 {
            // A world is too big for the stack a thread usually gets.
            let big = std::thread::Builder::new().stack_size(64 << 20);
            big.spawn_scoped(s, run).unwrap();
        }
    });
    let bad = bad.into_inner().unwrap();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    assert!(
        walks.into_inner() >= 3 * seeds.len(),
        "hardly anybody had a way home"
    );
}

/// Whatever stands about, a man who has a way to his squad finds it: he does not hang, tread
/// on the spot, go to and fro or half round the map. In 20,000 such yards all of 79,918 men do.
#[test]
fn every_man_finds_his_way_home() {
    all_get_home(&(1..=48).collect::<Vec<_>>());
}

/// Yards in which men hung, went to and fro or took a long way round while each search knew
/// only a part of what was about (BUG-575 to BUG-582).
#[test]
fn bug580_yards_where_men_went_astray() {
    all_get_home(&[
        81, 121, 244, 300, 429, 619, 645, 762, 770, 854, 893, 1175, 1293, 1322, 1336, 1598, 1623,
        1705, 1714, 1741, 1814, 1920, 3417, 5318, 5730, 8036, 8323, 9078, 10067, 14180, 14363,
        15182, 15371, 18026, 18662,
        // ... and between two ways round as long as each other.
        338, 3747, 14873,
    ]);
}

// ---- one man, one obstacle -----------------------------------------------------------------------

/// A wall, fence or prop of `half` (length, depth) metres at `(x, z)`, `yaw` from the x axis.
fn piece(id: u32, (x, z): (f32, f32), yaw: f32, half: (f32, f32)) -> FootWall {
    FootWall {
        entity_id: id,
        x,
        z,
        tangent_x: yaw.pcos(),
        tangent_z: yaw.psin(),
        half_len: half.0,
        half_depth: half.1,
        vaultable: false,
        breakable: false,
    }
}

/// Four walls round `(x, z)`, `half` metres from it, with a gap `wide` metres in the one on its
/// -z side.
fn yard_walls((x, z): (f32, f32), half: f32, wide: f32) -> Vec<FootWall> {
    let quarter = std::f32::consts::FRAC_PI_2;
    let part = 0.5 * (half - 0.5 * wide);
    let mut walls = vec![
        piece(1, (x, z + half), 0.0, (half, 0.15)),
        piece(2, (x + half, z), quarter, (half, 0.15)),
        piece(3, (x - half, z), quarter, (half, 0.15)),
    ];
    for side in [-1.0, 1.0] {
        let at = (x + side * (half - part), z - half);
        walls.push(piece(5 + side as u32, at, 0.0, (part, 0.15)));
    }
    walls
}

fn put_wreck(w: &mut SimWorld, (x, z): (f32, f32), yaw: f32) {
    w.wrecks.push(TankWreck {
        id: 7_000 + w.wrecks.len() as u32,
        faction: Faction::Wehrmacht,
        role: SquadRole::TankDestroyer,
        display_name: "Panther".into(),
        x,
        z,
        yaw,
        retail_squad: "panther_squad_mp".into(),
    });
}

pub(crate) fn put_house(w: &mut SimWorld, (x, z): (f32, f32), half: (f32, f32)) {
    let id = 50 + w.world_buildings.len() as u32;
    w.world_buildings.push(WorldBuilding {
        id,
        entity_id: id,
        x,
        z,
        radius: 5.0,
        hp: 1000.0,
        max_hp: 1000.0,
        num_slots: 12,
        num_squad_slots: 1,
        half_w: half.0,
        half_d: half.1,
        ..Default::default()
    });
    w.bake_house_nav();
}

/// A barracks at `(x, z)`; how near (m) a man comes to its middle.
fn put_barracks(w: &mut SimWorld, (x, z): (f32, f32)) -> f32 {
    let mut post = w.buildings.iter().find(|b| b.owner == 0).unwrap().clone();
    (post.id, post.x, post.z, post.kind) = (900, x, z, BuildingKind::Barracks);
    let r = building_obstacle_radius(post.kind);
    w.nav.set_obstacle_disc(x, z, r, true);
    w.buildings.push(post);
    r + STRUCTURE_MODEL_CLEARANCE
}

/// The test map with its flag at `flag`, or without one.
pub(crate) fn bare(flag: Option<(f32, f32)>) -> SimWorld {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.points.truncate(usize::from(flag.is_some()));
    if let Some((x, z)) = flag {
        (w.points[0].x, w.points[0].z) = (x, z);
    }
    w
}

/// A squad of Grenadiers that stands at `at`, in its places.
fn grenadiers(w: &mut SimWorld, at: (f32, f32)) -> SquadId {
    let id = stand(w, 1, SquadRole::LineInfantry, at, 0.0);
    steps(w, 2 * SIM_TICK_HZ as usize);
    id
}

/// One man's way back to his squad.
struct Back {
    /// Where he belongs, and where he was after every tick.
    place: (f32, f32),
    track: Vec<(f32, f32)>,
}

/// The first man of the squad `id`, which stands, finds himself at `at`: what he does in `secs`.
fn way_back(w: &mut SimWorld, id: SquadId, at: (f32, f32), secs: u32) -> Back {
    let place = men(w, id)[0];
    let sq = w.squads.get_mut(&id).unwrap();
    sq.slot_offsets[0] = (at.0 - sq.x, at.1 - sq.z);
    sq.gait.steps[0] = (0.0, 0.0);
    sq.slot_stuck_secs[0] = 0.0;
    let mut track = vec![at];
    for _ in 0..secs * SIM_TICK_HZ {
        w.step();
        track.push(men(w, id)[0]);
    }
    Back { place, track }
}

impl Back {
    /// The seconds until he was in his place for good.
    fn secs(&self) -> Option<f32> {
        let away = self.track.iter().rposition(|p| gap(*p, self.place) > 0.6);
        let there = away.map_or(0, |k| k + 1);
        (there < self.track.len()).then_some(there as f32 * SIM_DT)
    }

    fn walked(&self) -> f32 {
        self.track.windows(2).map(|s| gap(s[0], s[1])).sum()
    }

    /// How often he turned on his heel.
    fn turns(&self) -> usize {
        let steps: Vec<(f32, f32)> = self
            .track
            .windows(2)
            .map(|s| (s[1].0 - s[0].0, s[1].1 - s[0].1))
            .collect();
        let about = |s: &[(f32, f32)]| {
            let (a, b) = (s[0].0.phypot(s[0].1), s[1].0.phypot(s[1].1));
            a > 0.06 && b > 0.06 && s[0].0 * s[1].0 + s[0].1 * s[1].1 < -0.5 * a * b
        };
        steps.windows(2).filter(|s| about(s)).count()
    }

    /// He is back within `secs`, by a way no longer than `most` metres, and went straight on.
    fn went_well(&self, secs: f32, most: f32, what: &str) {
        let last = self.track[self.track.len() - 1];
        let (took, turns, walked) = (self.secs(), self.turns(), self.walked());
        assert!(
            took.is_some_and(|t| t <= secs),
            "{what}: he stands at {last:?}, his place is {:?} ({took:?} s)",
            self.place
        );
        assert!(turns <= 1, "{what}: {turns} about turns");
        assert!(walked <= most, "{what}: {walked:.1} m");
    }
}

/// The flag stands between a man and his squad. For a body's width to either side of the line
/// through it he pressed against the pole until his squad was a hundred metres away.
#[test]
fn bug565_a_flag_pole_holds_nobody() {
    let mut w = bare(Some((0.0, 0.0)));
    let id = grenadiers(&mut w, (0.0, -7.0));
    for k in -10..=10 {
        let side = k as f32 * 0.05;
        let back = way_back(&mut w, id, (side, 6.0), 10);
        back.went_well(8.0, 18.0, &format!("{side} m beside the pole's line"));
    }
    // A wall runs past the pole, too near for him to pass between them: he comes along it.
    let mut w = bare(Some((0.0, 0.0)));
    let beside = piece(1, (2.25, 0.0), std::f32::consts::FRAC_PI_2, (6.0, 0.61));
    w.nav.set_foot_walls(vec![beside]);
    let id = grenadiers(&mut w, (0.0, -10.0));
    for x in [0.2, 0.6, 1.0, 1.2] {
        let back = way_back(&mut w, id, (x, 5.0), 12);
        back.went_well(9.0, 22.0, &format!("along the wall, x = {x}"));
    }
}

/// A building goes up on a squad: its men walk out from under it. They were thrown out, four
/// metres in one tick.
#[test]
fn bug566_men_walk_out_of_a_building_founded_over_them() {
    for at in [(0.0, 0.0), (1.5, -1.0), (-2.5, 2.0), (0.6, 3.0)] {
        let mut w = bare(None);
        let id = grenadiers(&mut w, (0.0, 0.0));
        let near = put_barracks(&mut w, at);
        // A fence along its far side: nobody leaves across it.
        let fence = piece(1, (at.0, at.1 + near), 0.0, (14.0, 0.15));
        w.nav.set_foot_walls(vec![fence]);
        let deep = |p: &(f32, f32)| near - gap(*p, at);
        assert!(men(&w, id).iter().any(|p| deep(p) > 1.0), "{at:?}");
        for t in 0..4 * SIM_TICK_HZ {
            let was = men(&w, id);
            w.step();
            let now = men(&w, id);
            for (a, b) in was.iter().zip(&now) {
                let step = gap(*a, *b);
                assert!(step < 0.62, "{at:?}: a man moved {step:.2} m at once");
                assert!(b.1 < fence.z, "{at:?}: a man went over the fence");
            }
            if t >= 3 * SIM_TICK_HZ {
                let inside = now.iter().map(deep).fold(0.0, f32::max);
                assert!(inside < 0.05, "{at:?}: a man is still {inside:.2} m inside");
            }
        }
    }
    // The nearest way out leads over a wall: he goes out beside it.
    let mut w = bare(None);
    let at = (0.0, 2.6);
    let discs = [(0.0, 0.0, 3.0)];
    let out = |w: &SimWorld| movement::infantry_gait::way_out(&w.nav, &discs, at, NavAgent::Infantry, |_| true);
    assert!(out(&w).is_some_and(|p| p.0.abs() < 0.01 && p.1 > 3.4));
    let wall = piece(1, (0.0, 3.0), 0.0, (1.2, 0.05));
    w.nav.set_foot_walls(vec![wall]);
    let beside = out(&w).expect("a way out");
    assert!(
        !wall.segment_hits(at, beside, 0.0),
        "over the wall, to {beside:?}"
    );
}

/// A man on one side of a wreck, his squad on the other: he goes round it, one way. At one
/// corner he found that the last one was nearer, and went to and fro between them.
#[test]
fn bug567_a_man_goes_round_a_wreck_once() {
    for yaw in [0.0, 0.5, 0.8, 1.3] {
        let mut w = bare(None);
        put_wreck(&mut w, (0.0, 0.0), yaw);
        let id = grenadiers(&mut w, (0.0, -9.0));
        for k in 0..12 {
            let (s, c) = (k as f32 * std::f32::consts::TAU / 12.0).psin_cos();
            set_down(&mut w, id, (-9.0 * s, -9.0 * c), 0.0);
            steps(&mut w, SIM_TICK_HZ as usize);
            let back = way_back(&mut w, id, (5.0 * s, 5.0 * c), 10);
            back.went_well(8.0, 24.0, &format!("wreck {yaw}, from side {k}"));
        }
    }
}

/// A squad marches two metres from the edge of the map, as it may. Its men took a hundredth
/// of the map's width for the edge, and stood where they came to it.
#[test]
fn bug569_men_keep_up_along_the_edge_of_the_map() {
    for role in [SquadRole::LineInfantry, SquadRole::MachineGun] {
        let mut w = bare(None);
        let x = w.map.info.playable_width * 0.5 - 2.2;
        let id = stand(&mut w, 1, role, (x, -30.0), 0.0);
        steps(&mut w, 4);
        go(&mut w, id, x, 30.0, None);
        for _ in 0..30 * SIM_TICK_HZ {
            w.step();
            let sq = &w.squads[&id];
            let mut far = men(&w, id)
                .iter()
                .map(|p| gap(*p, (sq.x, sq.z)))
                .fold(0.0, f32::max);
            if sq.target_pos.is_none() {
                far = 0.0;
            }
            assert!(
                far < 6.0,
                "{role:?}: a man {far:.1} m from it at {:.1}",
                sq.z
            );
        }
        assert!(
            gap((w.squads[&id].x, w.squads[&id].z), (x, 30.0)) < 1.0,
            "{role:?}"
        );
        // They take their places along the edge, on this side of it.
        let edge = w.map.info.playable_width * 0.5;
        let room: Vec<f32> = men(&w, id).iter().map(|p| edge - p.0).collect();
        assert!(
            room.iter().all(|&r| r > 0.45),
            "{role:?}: off the map, {room:?}"
        );
        assert!(
            room.iter().any(|&r| r < 1.3),
            "{role:?}: nobody near it, {room:?}"
        );
    }
    // Two squads that stand too near each other there make room, and neither jumps off it.
    let mut w = bare(None);
    let x = w.map.info.playable_width * 0.5 - 2.05;
    let ids = [0.0, 0.8].map(|z| stand(&mut w, 1, SquadRole::LineInfantry, (x, z), 0.0));
    for _ in 0..4 * SIM_TICK_HZ {
        let was = ids.map(|id| (w.squads[&id].x, w.squads[&id].z));
        w.step();
        for (id, was) in ids.into_iter().zip(was) {
            let step = gap(was, (w.squads[&id].x, w.squads[&id].z));
            assert!(step < 0.2, "a squad moved {step:.2} m at once");
        }
    }
}

/// A wreck stands against the flag, nobody gets through between them. A man was sent round
/// the one into the other, and back.
#[test]
fn bug570_a_wreck_beside_a_flag() {
    for yaw in [0.0, 0.4, -0.7, 1.4] {
        let mut w = bare(Some((0.0, 0.0)));
        put_wreck(&mut w, (3.4, 0.6), yaw);
        let id = grenadiers(&mut w, (1.0, -10.0));
        for x in [-0.8, 0.0, 0.7, 1.4, 2.2, 3.0] {
            let back = way_back(&mut w, id, (x, 6.5), 12);
            back.went_well(10.0, 28.0, &format!("wreck {yaw}, from x = {x}"));
        }
    }
}

/// A wreck fills the only gap in a wall. A man climbs over it; he used to stand before it.
/// Where there is another gap he takes that.
#[test]
fn bug571_a_wreck_in_the_only_gap_is_climbed() {
    for (spare, over) in [(false, true), (true, false)] {
        let mut w = bare(None);
        let mut walls = yard_walls((0.0, 0.0), 7.0, 3.2);
        if spare {
            // The wall on the far side ends short of the corner.
            walls[0] = piece(1, (-2.0, 7.0), 0.0, (5.0, 0.15));
        }
        w.nav.set_foot_walls(walls);
        put_wreck(&mut w, (0.0, -7.0), 0.0);
        let id = grenadiers(&mut w, (0.0, -16.0));
        let back = way_back(&mut w, id, (0.5, 0.0), 30);
        let hulls = w.m84_wreck_hulls_near(0.0, -7.0, 10.0);
        let on = |p: &&(f32, f32)| hulls.iter().any(|h| h.clips(p.0, p.1, 0.0));
        let climbed = back.track.iter().filter(on).count() > 0;
        assert_eq!(climbed, over, "another gap: {spare}");
        assert!(
            back.secs().is_some_and(|t| t < 28.0),
            "another gap: {spare}"
        );
        assert!(back.turns() <= 1, "another gap: {spare}");
    }
}

/// Under fire the men crawl like their squad, and lie still with it once pinned. They ran on
/// to where they were to stand.
#[test]
fn bug572_men_under_fire_are_no_faster_than_their_squad() {
    for (suppression, pace) in [(0.5, SUPPRESSED_SPEED_MULT), (1.0, PINNED_SPEED_MULT)] {
        let mut w = bare(None);
        let id = grenadiers(&mut w, (0.0, -12.0));
        // Seven metres from the end they walk to where they will stand.
        go(&mut w, id, 0.0, 0.0, None);
        steps(&mut w, 12);
        let stride = w.squads[&id].speed * SIM_DT;
        for t in 0..6 * SIM_TICK_HZ {
            w.squads.get_mut(&id).unwrap().suppression = suppression;
            let was = men(&w, id);
            w.step();
            if t < 4 {
                continue;
            }
            for (a, b) in was.iter().zip(men(&w, id)) {
                let step = gap(*a, b) / stride;
                assert!(
                    step <= pace * movement::infantry_gait::RUN_STRIDES + 0.02,
                    "{suppression}: a man makes {step:.2} strides"
                );
            }
        }
        // One who comes back to a squad that stands there crawls as well.
        let back = {
            let sq = w.squads.get_mut(&id).unwrap();
            sq.target_pos = None;
            sq.waypoints.clear();
            (sq.x + 5.0, sq.z + 1.0)
        };
        w.squads.get_mut(&id).unwrap().slot_offsets[0] = (5.0, 1.0);
        for _ in 0..2 * SIM_TICK_HZ {
            w.squads.get_mut(&id).unwrap().suppression = suppression;
            w.step();
        }
        let made = gap(men(&w, id)[0], back) / (2.0 * w.squads[&id].speed);
        assert!(
            (0.5 * pace..=1.1 * pace).contains(&made),
            "{suppression}: {made:.2} of his pace"
        );
    }
}

/// Posts and crates beside a man, from every side. The first leg of his route, planned from
/// the middle of his cell, led him into the corner of one, and he hung there.
#[test]
fn bug573_a_post_by_his_side_holds_nobody() {
    for (half, turned) in [((0.25, 0.25), 0.0), ((0.6, 0.45), 0.4), ((1.0, 0.3), 1.1)] {
        for (x, z) in [(0.0, 0.0), (0.7, 0.4), (1.2, -0.9)] {
            let mut w = bare(None);
            let post = piece(1, (x, z), turned, half);
            w.nav.set_foot_walls(vec![post]);
            let id = grenadiers(&mut w, (x, z - 9.0));
            for k in 0..16 {
                let (s, c) = (k as f32 * std::f32::consts::TAU / 16.0).psin_cos();
                // As near as he may stand to it.
                let from = (0..40)
                    .map(|d| 0.4 + d as f32 * 0.05)
                    .map(|d| (x + s * d, z + c * d))
                    .find(|p| !post.contains(p.0, p.1, FOOT_WALL_PAD_M + 0.03))
                    .unwrap();
                let back = way_back(&mut w, id, from, 8);
                back.went_well(6.0, 16.0, &format!("{half:?} at ({x}, {z}), side {k}"));
            }
        }
    }
}

/// One place of a gun crew is moved out of a house: only the man it belongs to hears of it.
/// All of them were handed out again every tick, by who stood nearest.
#[test]
fn bug574_one_moved_place_moves_nobody_else() {
    let mut w = bare(None);
    let id = stand(&mut w, 1, SquadRole::Mortar, (0.0, 0.0), 0.0);
    steps(&mut w, 8);
    let sq = w.squads.get_mut(&id).unwrap();
    let n = sq.models as usize;
    let held = sq.slot_goal_offsets[..n].to_vec();
    assert!(n >= 3, "{n} men");
    // The men are on their way, each of them nearest to somebody else's place.
    for i in 0..n {
        let (to, own) = (held[(i + 1) % n], held[i]);
        sq.slot_offsets[i] = (to.0 * 0.9 + own.0 * 0.1, to.1 * 0.9 + own.1 * 0.1);
    }
    let mut goal = held.clone();
    goal[1] = (goal[1].0 + 0.9, goal[1].1 + 1.1);
    let moved = goal[1];
    goal.rotate_left(1);
    movement::infantry_flow::set_formation_goal_nearest(sq, goal);
    for (i, &own) in held.iter().enumerate() {
        let want = if i == 1 { moved } else { own };
        let has = sq.slot_goal_offsets[i];
        assert!(
            gap(has, want) < 0.05,
            "man {i} is sent to {has:?}, not {want:?}"
        );
    }
}

/// A fence runs along a house, so near that the nearest way out from between them leads into
/// the house, which puts a man back. He leaves by the end of the fence.
#[test]
fn bug576_out_from_between_a_house_and_a_fence() {
    for fence in [3.9, 3.7] {
        let mut w = bare(None);
        put_house(&mut w, (0.0, 0.0), (4.0, 3.0));
        w.nav
            .set_foot_walls(vec![piece(1, (0.0, fence), 0.0, (3.2, 0.1))]);
        let id = grenadiers(&mut w, (0.0, 12.0));
        for x in [-2.4, -1.0, 0.0, 0.7, 2.0, 3.0] {
            let back = way_back(&mut w, id, (x, 3.5), 14);
            back.went_well(10.0, 24.0, &format!("fence at {fence}, from x = {x}"));
        }
    }
    // ... and a wreck, whose way out leads into the house as well.
    let mut w = bare(None);
    put_house(&mut w, (0.0, 0.0), (4.0, 3.0));
    put_wreck(&mut w, (0.0, 5.3), std::f32::consts::FRAC_PI_2);
    let id = grenadiers(&mut w, (0.0, 14.0));
    for x in [-2.0, -0.5, 0.8, 2.4] {
        let back = way_back(&mut w, id, (x, 3.45), 16);
        assert!(back.secs().is_some_and(|t| t < 14.0), "wreck, from x = {x}");
    }
}

/// A vehicle died against a building, with a man between them: the building put him out into
/// the clearance of the wreck and the wreck put him back, every tick, for as long as his squad
/// lived.
#[test]
fn bug600_out_from_between_a_wreck_and_a_building() {
    for room in [0.05f32, 0.3, 0.6, 0.85] {
        for (yaw, side) in [(0.0f32, 0.0f32), (0.3, 1.0), (-0.5, -2.0)] {
            let mut w = bare(None);
            let near = put_barracks(&mut w, (0.0, 0.0));
            let wall = near - STRUCTURE_MODEL_CLEARANCE;
            put_wreck(&mut w, (side, 20.0), std::f32::consts::FRAC_PI_2 + yaw);
            // Up to the building until `room` is left between them.
            let gap_at = |z: f32, w: &mut SimWorld| {
                w.wrecks[0].z = z;
                let hulls = w.m84_wreck_hulls_near(0.0, 0.0, 40.0);
                let rim = (0..720).map(|k| (k as f32 * 0.5).to_radians().psin_cos());
                let hit = |c: f32| {
                    let mut rim = rim.clone();
                    rim.any(|(s, t)| hulls[0].clips(wall * s, wall * t, c))
                };
                hit(room)
            };
            let z = (0..400).map(|k| 14.0 - 0.025 * k as f32);
            let z = z.into_iter().find(|&z| gap_at(z, &mut w)).expect("near it");
            let id = grenadiers(&mut w, (side, z + 9.0));
            let hulls = w.m84_wreck_hulls_near(0.0, 0.0, 40.0);
            for k in -4..=4 {
                let (s, c) = (k as f32 * 0.12).psin_cos();
                let from = ((wall + 0.5 * room) * s, (wall + 0.5 * room) * c);
                if !hulls[0].clips(from.0, from.1, 0.45) {
                    continue;
                }
                let back = way_back(&mut w, id, from, 16);
                let what = format!("{room} m, wreck {yaw} at {side}, man {k}");
                back.went_well(13.0, 30.0, &what);
            }
        }
    }
    // The building is founded over him, and the wreck lies where he would come out of it: he
    // comes out beside both.
    for deep in [0.4, 1.0, 1.8] {
        let mut w = bare(None);
        let near = put_barracks(&mut w, (0.0, 0.0));
        put_wreck(&mut w, (0.3, near + 1.0), std::f32::consts::FRAC_PI_2);
        let hulls = w.m84_wreck_hulls_near(0.0, 0.0, 40.0);
        let around = movement::infantry_gait::Surroundings {
            nav: &w.nav,
            hulls: &hulls,
            discs: &w.structure_footprints(),
            houses: &[],
            foot: NavAgent::Infantry,
            map: (128.0, 128.0).into(),
        };
        let at = (0.0, near - deep);
        let out = around.exit(at, false).expect("a way out");
        assert!(
            !hulls[0].clips(out.0, out.1, 0.44),
            "{deep} m deep: {out:?} is at the wreck"
        );
        assert!(
            gap(out, (0.0, 0.0)) > near - 0.06,
            "{deep} m deep: {out:?} is inside"
        );
    }
}

/// The only way out of a yard is a gap just wide enough for a man. The grid does not show it,
/// so no route led there: he stood in the middle of a cell while his squad went on.
#[test]
fn bug577_a_gap_the_grid_does_not_show() {
    for (half, x, wide) in [(3.0, 0.0, 1.0), (4.0, 0.3, 0.95), (7.0, -0.2, 1.1)] {
        let mut w = bare(None);
        w.nav.set_foot_walls(yard_walls((x, 0.0), half, wide));
        let id = grenadiers(&mut w, (x, -half - 6.0));
        for from in [
            (x, 0.5),
            (x + half - 1.0, half - 1.0),
            (x - half + 1.0, 0.0),
        ] {
            let grid = w
                .nav
                .leg_clear_for((x, 0.0), (x, -half - 6.0), NavAgent::Infantry);
            assert!(grid, "a man walks straight through a gap of {wide} m");
            let back = way_back(&mut w, id, from, 14);
            back.went_well(12.0, 34.0, &format!("{wide} m wide, from {from:?}"));
        }
    }
}

/// A wire fence, no thicker than a finger, half way between a man and his place: the step he
/// makes knows the walls about him, and the look ahead went by samples.
#[test]
fn bug578_a_wire_fence_half_way() {
    for x in [-1.0, 0.0, 0.4, 1.0] {
        let mut w = bare(None);
        w.nav
            .set_foot_walls(vec![piece(1, (x, 0.0), 0.0, (4.0, 0.02))]);
        let id = grenadiers(&mut w, (0.0, -5.0));
        for from in [(0.0, 2.5), (0.0, 6.0), (1.5, 9.0), (-2.0, 4.0)] {
            let back = way_back(&mut w, id, from, 12);
            back.went_well(9.0, 26.0, &format!("fence at {x}, from {from:?}"));
        }
    }
}

/// A fence along the middle of a row of cells makes a pocket of each of them, and counted as
/// open ground. A man whose place fell into it stepped in and was put out again for good.
#[test]
fn bug579_nobody_belongs_in_a_fence() {
    for (x, half_depth) in [(5.14, 0.2), (5.0, 0.05), (4.8, 0.4)] {
        let mut w = bare(None);
        let along_z = std::f32::consts::FRAC_PI_2;
        let fence = piece(1, (x, -12.5), along_z, (4.35, half_depth));
        w.nav.set_foot_walls(vec![fence]);
        let id = grenadiers(&mut w, (2.55, -12.57));
        // One of them was set down on its far side.
        steps(&mut w, 8 * SIM_TICK_HZ as usize);
        for _ in 0..3 * SIM_TICK_HZ {
            let was = men(&w, id);
            w.step();
            for (i, (a, b)) in was.iter().zip(men(&w, id)).enumerate() {
                assert!(gap(*a, b) < 0.02, "x = {x}: man {i} fidgets at {b:?}");
                assert!(b.0 < x, "x = {x}: man {i} stands beyond it");
                let inside = fence.contains(b.0, b.1, FOOT_WALL_PAD_M - 0.02);
                assert!(!inside, "x = {x}: man {i} stands in it, {b:?}");
            }
        }
    }
    // Wherever a wall stands and whatever is about it: no ground to stand on.
    for (w, seed) in (0..24).map(|seed| (strewn(seed).0, seed)) {
        let discs = w.structure_footprints();
        for k in 0..60 * 60 {
            let at = ((k % 60) as f32 / 3.0 - 10.0, (k / 60) as f32 / 3.0 - 10.0);
            let foot = NavAgent::Infantry;
            assert!(
                !w.nav.is_foot_wall_world_for(at.0, at.1, false)
                    || soldier_nav_blocked_for(&w.nav, &discs, at.0, at.1, foot),
                "yard {seed}: {at:?}"
            );
        }
    }
}

/// Through the very point between two closed cells that touch at a corner there is no way.
#[test]
fn bug580_no_way_between_two_cells_that_touch() {
    let mut w = bare(None);
    let shut = |w: &mut SimWorld, at: (f32, f32)| w.nav.set_obstacle_disc(at.0, at.1, 0.5, true);
    let open = |w: &SimWorld| {
        w.nav
            .leg_clear_for((-1.0, -1.0), (1.0, 1.0), NavAgent::Infantry)
    };
    assert!(open(&w));
    shut(&mut w, (1.0, -1.0));
    assert!(open(&w), "past one of them");
    shut(&mut w, (-1.0, 1.0));
    assert!(!open(&w), "between the two");
    let id = grenadiers(&mut w, (3.0, 3.0));
    let back = way_back(&mut w, id, (-3.0, -3.0), 8);
    back.went_well(6.0, 16.0, "round the two cells");
}

/// Round the corner of a house to a place less than three metres off, and places that lie in a
/// house. The house put a man back every tick, so he never made headway and never hung either.
#[test]
fn bug581_a_house_is_in_the_way() {
    let mut w = bare(None);
    put_house(&mut w, (0.0, 0.0), (4.0, 3.0));
    let id = grenadiers(&mut w, (8.0, 0.0));
    let place = men(&w, id)[0];
    let round = (place.0 - 2.4, place.1.signum() * 3.6);
    let back = way_back(&mut w, id, round, 6);
    back.went_well(4.0, 12.0, "round the corner");
    // Half of their places lie in the house, in the one behind it or between the two.
    for (x, z) in [(6.0, 0.0), (5.2, 1.0), (4.8, -2.0), (0.5, 4.4), (-1.0, 3.6)] {
        let mut w = bare(None);
        put_house(&mut w, (0.0, 0.0), (4.0, 3.0));
        put_house(&mut w, (3.0, -4.0), (2.5, 3.0));
        let id = grenadiers(&mut w, (x, z));
        steps(&mut w, 8 * SIM_TICK_HZ as usize);
        let houses: Vec<HouseBox> = w.world_buildings.iter().map(HouseBox::of).collect();
        for _ in 0..3 * SIM_TICK_HZ {
            let was = men(&w, id);
            w.step();
            for (i, (a, b)) in was.iter().zip(men(&w, id)).enumerate() {
                assert!(gap(*a, b) < 0.02, "({x}, {z}): man {i} fidgets at {b:?}");
                assert!(!houses.iter().any(|h| h.holds(b)), "({x}, {z}): man {i}");
            }
        }
    }
}

/// A place in the clearance of a building or a flag: the man stands beside it, where his squad
/// is, and stands still.
#[test]
fn bug582_places_beside_a_building() {
    let mut w = bare(None);
    let near = put_barracks(&mut w, (0.0, 0.0));
    let id = grenadiers(&mut w, (near + 1.0, 0.0));
    for (x, z) in [
        (near + 1.0, 0.0),
        (near + 0.8, 2.0),
        (0.0, near + 0.8),
        (-0.7 * near - 0.8, -0.7 * near - 0.8),
    ] {
        set_down(&mut w, id, (x, z), 0.0);
        steps(&mut w, 4 * SIM_TICK_HZ as usize);
        let was = men(&w, id);
        steps(&mut w, SIM_TICK_HZ as usize);
        let middle = (w.squads[&id].x, w.squads[&id].z);
        for (i, (a, b)) in was.iter().zip(men(&w, id)).enumerate() {
            assert!(gap(*a, b) < 0.02, "({x}, {z}): man {i} fidgets at {b:?}");
            assert!(
                gap(b, (0.0, 0.0)) > near - 0.02,
                "({x}, {z}): man {i} in it"
            );
            let far_side = b.0 * middle.0 + b.1 * middle.1 < -0.05;
            assert!(!far_side, "({x}, {z}): man {i} stands behind it, {b:?}");
        }
    }
    // The spot itself: on the ring, no farther round it than a quarter turn from the squad.
    let discs = [(0.0, 0.0, 5.0), (20.0, 0.0, CAPTURE_FLAG_OBSTACLE_M)];
    let beside = |at| movement::infantry_gait::beside(&discs, (0.0, 8.0), at);
    let ring = 5.0 + STRUCTURE_MODEL_CLEARANCE;
    assert_eq!(beside((0.0, 6.0)), (0.0, 6.0), "outside it stays");
    let at = beside((0.0, 4.0));
    assert!(gap(at, (0.0, ring)) < 0.01, "{at:?}");
    let at = beside((1.0, -4.0));
    assert!(gap(at, (ring, 0.0)) < 0.01, "{at:?}");
    // Round a flag pole anybody may stand where he is.
    let at = beside((20.0, -0.5));
    assert!(at.1 < -1.0, "{at:?}");
}

/// Fences shut a man in: he climbs over one. A squad that was called back in the middle of a
/// hop left men between two fences for the rest of the match.
#[test]
fn bug583_shut_in_by_fences_a_man_climbs() {
    // (a gap to leave by, fences nobody climbs)
    for (gap_m, vaultable) in [(0.0, true), (3.0, true), (0.0, false)] {
        let mut w = bare(None);
        let mut walls = yard_walls((0.0, 0.0), 2.5, gap_m);
        for wall in &mut walls {
            wall.vaultable = vaultable;
        }
        w.nav.set_foot_walls(walls.clone());
        // On the side away from the gap.
        let id = grenadiers(&mut w, (0.0, 11.0));
        let back = way_back(&mut w, id, (0.4, 0.3), 14);
        let over = |s: &[(f32, f32)]| {
            let hit = |f: &FootWall| f.segment_hits(s[0], s[1], 0.0);
            walls.iter().any(hit)
        };
        let climbed = back.track.windows(2).any(over);
        let shut_in = gap_m == 0.0;
        let what = format!("gap {gap_m}, vaultable {vaultable}");
        assert_eq!(climbed, shut_in && vaultable, "{what}");
        assert_eq!(back.secs().is_some(), !shut_in || vaultable, "{what}");
        assert!(back.turns() <= 1, "{what}: {} about turns", back.turns());
    }
}

/// The grid shuts whole cells, up to a metre beyond the outline of a house. A squad put out of
/// the house stands in there with its middle, and men who came from outside tried for good to
/// get in to their places there.
#[test]
fn bug584_a_squad_stands_against_a_house() {
    for (half, z) in [((4.0, 3.0), 3.45), ((5.2, 2.3), 2.8), ((3.0, 4.2), 4.7)] {
        for x in [-3.6, -2.0, -0.7, 0.0, 1.3, 2.9] {
            let mut w = bare(None);
            put_house(&mut w, (0.0, 0.0), half);
            let id = grenadiers(&mut w, (x, z));
            let sq = w.squads.get_mut(&id).unwrap();
            for (i, o) in sq.slot_offsets.iter_mut().enumerate() {
                *o = (i as f32 - 1.5, 5.0);
            }
            steps(&mut w, 8 * SIM_TICK_HZ as usize);
            for _ in 0..2 * SIM_TICK_HZ {
                let was = men(&w, id);
                w.step();
                for (i, (a, b)) in was.iter().zip(men(&w, id)).enumerate() {
                    let what = format!("{half:?}, squad at ({x}, {z}), man {i} at {b:?}");
                    assert!(gap(*a, b) < 0.02, "{what} fidgets");
                    let beside = b.0.abs() > half.0;
                    assert!(beside || b.1 > half.1, "{what} is behind the house");
                }
            }
        }
    }
}

/// A man's place is in a niche of the walls whose opening the grid does not show: his route led
/// up to the walls only, and there he stood for as long as his squad did.
#[test]
fn bug584_a_place_the_grid_shuts_off() {
    let mut w = bare(None);
    let id = stand(&mut w, 1, SquadRole::LineInfantry, (0.07, 2.53), 1.6);
    steps(&mut w, 2 * SIM_TICK_HZ as usize);
    let place = men(&w, id)[0];
    assert!(gap(place, (-0.7, 5.4)) < 0.1, "his place is {place:?}");
    let quarter = std::f32::consts::FRAC_PI_2;
    w.nav.set_foot_walls(vec![
        piece(1, (0.6, 6.9), 0.0, (2.0, 0.1)),
        piece(2, (-1.4, 5.4), quarter, (1.5, 0.1)),
        piece(3, (2.6, 5.4), quarter, (1.5, 0.1)),
        piece(4, (1.45, 4.0), 0.0, (1.15, 0.02)),
    ]);
    for from in [(3.0, 1.0), (1.0, 3.0), (5.0, 5.0), (0.6, 8.0), (-3.0, 7.0)] {
        let route = w
            .nav
            .find_path_for(from.0, from.1, place.0, place.1, NavAgent::Infantry);
        let ends = route[route.len() - 1];
        assert!(
            gap(ends, place) > 1.0,
            "the planner knows the way: {route:?}"
        );
        let back = way_back(&mut w, id, from, 10);
        back.went_well(8.0, 20.0, &format!("from {from:?}"));
    }
}

/// A man thirty metres behind his squad runs round what lies between, no faster than he can. He
/// went straight through houses and hedges at 10 m/s.
#[test]
fn bug591_far_behind_he_goes_round_too() {
    let mut w = bare(None);
    put_house(&mut w, (0.0, 0.0), (7.0, 4.0));
    w.nav.set_obstacle_rect(0.0, -9.0, 9.0, 1.2, 0.0, true);
    let id = grenadiers(&mut w, (0.0, 15.0));
    let back = way_back(&mut w, id, (0.5, -16.0), 18);
    back.went_well(15.0, 45.0, "behind a house and a hedge");
    for step in back.track.windows(2) {
        let (x, z) = step[1];
        assert!(
            !w.nav.is_blocked_world_for(x, z, NavAgent::Infantry),
            "he walks through something at ({x}, {z})"
        );
        let pace = gap(step[0], step[1]) / SIM_DT;
        assert!(pace < 5.6, "{pace:.1} m/s at ({x}, {z})");
    }
}

/// A squad sets out along a wall, one of its men on the other side of it: he goes round its end
/// at once. He kept step with the others until something barred his way, at the far end of the
/// wall, and had all the way back to go.
#[test]
fn bug591_on_the_wrong_side_of_a_wall() {
    let mut w = bare(None);
    let quarter = std::f32::consts::FRAC_PI_2;
    let wall = piece(1, (20.0, 0.0), 0.0, (24.0, 0.15));
    w.nav
        .set_foot_walls(vec![wall, piece(2, (44.0, -10.0), quarter, (10.0, 0.15))]);
    let id = grenadiers(&mut w, (0.0, 3.0));
    way_back(&mut w, id, (1.0, -1.5), 0);
    go(&mut w, id, 70.0, 3.0, None);
    let mut farthest = 0.0f32;
    let there = (0..12 * SIM_TICK_HZ).find(|_| {
        w.step();
        let sq = &w.squads[&id];
        let man = men(&w, id)[0];
        farthest = farthest.max(gap(man, (sq.x, sq.z)));
        wall.local(man.0, man.1).1 > 0.0
    });
    assert!(
        there.is_some_and(|k| k < 6 * SIM_TICK_HZ),
        "on the right side: {there:?}"
    );
    assert!(farthest < 14.0, "{farthest:.1} m behind");
}

// ---- over walls -------------------------------------------------------------------------------------

/// A Conscript squad with Auto-Vault on stands at `(0, -12)`, among `walls`.
fn over_walls(walls: Vec<FootWall>) -> (SimWorld, SquadId) {
    let mut w = bare(None);
    let climbable = |mut wall: FootWall| {
        // The ids from 100 on are nobody's to climb.
        wall.vaultable = wall.entity_id < 100;
        wall
    };
    w.nav
        .set_foot_walls(walls.into_iter().map(climbable).collect());
    w.apply_commands(0, &[SimCommand::SetAutoVault { enabled: true }]);
    let id = stand(&mut w, 0, SquadRole::LineInfantry, (0.0, -12.0), 0.0);
    steps(&mut w, 4);
    (w, id)
}

/// Every man of `id` stands on the side of `wall` where its middle is.
fn all_on_one_side(w: &SimWorld, id: SquadId, wall: &FootWall) -> bool {
    let sq = &w.squads[&id];
    let side = |p: (f32, f32)| wall.local(p.0, p.1).1 > 0.0;
    men(w, id).iter().all(|&p| side(p) == side((sq.x, sq.z)))
}

/// Sent to a spot right behind a wall, a squad lands on it: it ran past and stepped back.
#[test]
fn bug561_a_spot_right_behind_a_wall() {
    for behind in [0.7f32, 0.9, 1.3, 2.0] {
        for slant in [0.0f32, 0.6] {
            let what = format!("{behind} m behind it, {slant}");
            let wall = piece(1, (0.0, 0.0), slant, (30.0, 0.15));
            let (mut w, id) = over_walls(vec![wall]);
            let goal = wall.world(0.0, behind);
            go(&mut w, id, goal.0, goal.1, None);
            let mut farthest = 0.0f32;
            for _ in 0..14 * SIM_TICK_HZ {
                w.step();
                let sq = &w.squads[&id];
                farthest = farthest.max(wall.local(sq.x, sq.z).1);
            }
            let sq = &w.squads[&id];
            let off = gap((sq.x, sq.z), goal);
            assert!(off < 0.4, "{what}: it stands {off:.1} m off");
            assert!(
                farthest < behind + 0.4,
                "{what}: it ran on to {farthest:.1} m"
            );
            assert!(all_on_one_side(&w, id, &wall), "{what}: {:?}", men(&w, id));
        }
    }
}

/// A squad goes over a wall, whatever lies where it would come down: a second fence, a post,
/// or the thickness of the wall itself. A hop that found no room was off, the squad pressed
/// against the wall and its men stayed behind on the fence.
#[test]
fn bug568_there_is_room_to_land_somewhere() {
    let fence = |id, z| piece(id, (0.0, z), 0.0, (30.0, 0.15));
    let mut cases = vec![
        (
            "a post",
            vec![fence(1, 0.0), piece(100, (0.0, 1.3), 0.0, (0.4, 0.3))],
        ),
        (
            "a beam",
            vec![fence(1, 0.0), piece(100, (0.0, 1.5), 0.0, (1.8, 0.3))],
        ),
        ("a thick wall", vec![piece(1, (0.0, 0.0), 0.8, (30.0, 0.7))]),
        (
            "a thicker one",
            vec![piece(1, (0.0, 0.0), -0.9, (30.0, 0.9))],
        ),
    ];
    for lane in [0.8, 1.0, 1.3, 1.6, 1.9] {
        cases.push(("a second fence", vec![fence(1, 0.0), fence(2, lane)]));
    }
    for (what, walls) in cases {
        let what = format!("{what}, {:?}", walls.last().map(|w| (w.z, w.half_depth)));
        let (mut w, id) = over_walls(walls.clone());
        go(&mut w, id, 0.0, 12.0, None);
        let mut idle = 0;
        for _ in 0..16 * SIM_TICK_HZ {
            let was = (w.squads[&id].x, w.squads[&id].z);
            w.step();
            let sq = &w.squads[&id];
            let there = gap((sq.x, sq.z), (0.0, 12.0)) < 1.0;
            idle += u32::from(!there && gap(was, (sq.x, sq.z)) < 0.05);
        }
        let sq = &w.squads[&id];
        let at = (sq.x, sq.z);
        assert!(gap(at, (0.0, 12.0)) < 1.0, "{what}: it stands at {at:?}");
        assert!(idle <= 6, "{what}: it stood for {idle} ticks on the way");
        for wall in walls.iter().filter(|w| w.vaultable || w.entity_id < 100) {
            let men = men(&w, id);
            assert!(all_on_one_side(&w, id, wall), "{what}: {men:?}");
        }
    }
}

/// Called back in the middle of a hop, or told to walk round from now on, a squad leaves
/// nobody behind the wall.
#[test]
fn bug568_nobody_stays_behind_the_wall() {
    // The enemy's end of the map lies beyond the wall, so it has to come back round it.
    for after in [1, 3, 5, 8] {
        for retreats in [true, false] {
            let what = format!("{after} ticks after the hop, retreat {retreats}");
            let wall = piece(1, (4.0, 0.0), std::f32::consts::FRAC_PI_2, (14.0, 0.15));
            let (mut w, id) = over_walls(vec![wall]);
            set_down(&mut w, id, (-6.0, 0.0), std::f32::consts::FRAC_PI_2);
            steps(&mut w, 8);
            go(&mut w, id, 16.0, 0.0, None);
            let mut waited = 0;
            while !w.is_vaulting(id) {
                w.step();
                waited += 1;
                assert!(waited < 10 * SIM_TICK_HZ, "{what}: never came to the wall");
            }
            steps(&mut w, after);
            if retreats {
                w.apply_commands(0, &[SimCommand::Retreat { squad_id: id }]);
            } else {
                w.m60.vault_ban.insert(id, 80);
            }
            steps(&mut w, 7 * SIM_TICK_HZ as usize);
            let sq = &w.squads[&id];
            let far = men(&w, id)
                .iter()
                .map(|p| gap(*p, (sq.x, sq.z)))
                .fold(0.0, f32::max);
            assert!(far < 9.0, "{what}: a man is {far:.1} m from his squad");
            let hung = sq.slot_stuck_secs.iter().take(sq.models as usize);
            assert!(hung.into_iter().all(|&t| t < 1.5), "{what}: a man hangs");
        }
    }
}

/// The joint between two lengths of a fence is part of it: a squad whose middle came to one,
/// 30 cm wide, was sent through it, and its men walked round the fence or hung on it. Past the
/// end of a fence nobody climbs.
#[test]
fn bug590_over_the_joint_of_a_fence() {
    for (joint, tilt) in [(0.1f32, 0.0f32), (0.3, 0.0), (0.3, 0.12), (0.5, -0.1)] {
        let what = format!("a joint of {joint} m, {tilt}");
        let half = 12.0;
        let end = 0.5 * joint;
        let left = (-end - half * tilt.pcos(), -half * tilt.psin());
        let right = (end + half * tilt.pcos(), -half * tilt.psin());
        let walls = [
            piece(1, left, tilt, (half, 0.13)),
            piece(2, right, -tilt, (half, 0.13)),
        ];
        let (mut w, id) = over_walls(walls.to_vec());
        go(&mut w, id, 0.0, 12.0, None);
        let (mut vaults, mut round) = (false, 0.0f32);
        for _ in 0..14 * SIM_TICK_HZ {
            w.step();
            vaults |= w.is_vaulting(id);
            round = men(&w, id).iter().fold(round, |far, p| far.max(p.0.abs()));
        }
        let sq = &w.squads[&id];
        assert!(vaults, "{what}: no hop");
        assert!(
            gap((sq.x, sq.z), (0.0, 12.0)) < 1.0,
            "{what}: {:?}",
            (sq.x, sq.z)
        );
        assert!(round < 8.0, "{what}: a man was {round:.1} m to the side");
        let over = men(&w, id).iter().all(|p| p.1 > 6.0);
        assert!(over, "{what}: {:?}", men(&w, id));
    }
    // Its end lies 25 cm beside the way.
    let (mut w, id) = over_walls(vec![piece(1, (-12.25, 0.0), 0.0, (12.0, 0.13))]);
    go(&mut w, id, 0.0, 12.0, None);
    for _ in 0..14 * SIM_TICK_HZ {
        w.step();
        assert!(!w.is_vaulting(id));
    }
    assert!(men(&w, id).iter().all(|p| p.1 > 6.0), "{:?}", men(&w, id));
}

/// Between a fence and something nobody climbs, 30 cm behind it: no spot in there is outside
/// both, and a man who had come down in it stayed for minutes.
#[test]
fn bug568_out_of_a_notch() {
    let mut w = bare(None);
    let fence = FootWall {
        vaultable: true,
        ..piece(1, (0.0, 0.0), 0.0, (8.0, 0.1))
    };
    let shed = piece(2, (0.0, 2.4), 0.0, (8.5, 2.0));
    let ends = [-8.4, 8.4].map(|x| piece(3, (x, 0.0), std::f32::consts::FRAC_PI_2, (3.0, 0.3)));
    w.nav.set_foot_walls(vec![fence, shed, ends[0], ends[1]]);
    let at = (0.5, 0.25);
    assert_eq!(w.nav.foot_exit_point(at.0, at.1, false), None);
    let out = w.nav.foot_notch_exit(at, false).expect("a way out");
    assert!(
        out.1 < -0.5,
        "over the fence, not through the shed: {out:?}"
    );
    assert_eq!(
        w.nav.foot_notch_exit((0.0, -3.0), false),
        None,
        "in the open"
    );
    let id = grenadiers(&mut w, (0.0, -7.0));
    for x in [-4.0, 0.5, 3.0] {
        let back = way_back(&mut w, id, (x, 0.25), 8);
        back.went_well(6.0, 14.0, &format!("from x = {x}"));
    }
}

/// How often `id` went over a wall in the next `secs`, and how far its middle walked in the last
/// three of them.
fn hops_and_fidgets(w: &mut SimWorld, id: SquadId, secs: u32) -> (usize, f32) {
    let (mut hops, mut in_the_air, mut fidgets) = (0, false, 0.0);
    for k in 0..secs * SIM_TICK_HZ {
        let was = (w.squads[&id].x, w.squads[&id].z);
        w.step();
        hops += usize::from(w.is_vaulting(id) && !in_the_air);
        in_the_air = w.is_vaulting(id);
        if k >= (secs - 3) * SIM_TICK_HZ {
            fidgets += gap(was, (w.squads[&id].x, w.squads[&id].z));
        }
    }
    (hops, fidgets)
}

/// What a squad is sent to do about the walls strewn round the origin.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Errand {
    Among,
    Beyond,
    /// Beyond them, and called home when its middle has been on top of a wall for a few ticks.
    Home,
}

/// Low walls, higher ones and closed ground strewn round the origin; a squad that climbs, twelve
/// metres off; and where it is sent.
fn strewn_walls(seed: u64) -> (SimWorld, SquadId, Vec<FootWall>, Errand, (f32, f32), usize) {
    use std::f32::consts::{PI, TAU};
    let mut dice = Dice(seed.wrapping_mul(0x517c_c1b7_2722_0a95));
    let mut w = bare(None);
    for _ in 0..dice.of(4) {
        let (a, r) = (dice.between(0.0, TAU), dice.between(2.5, 6.5));
        let half = (dice.between(1.0, 3.0), dice.between(1.0, 3.0));
        let (at, yaw) = ((a.pcos() * r, a.psin() * r), dice.between(0.0, PI));
        w.nav
            .set_obstacle_rect(at.0, at.1, half.0, half.1, yaw, true);
    }
    let walls: Vec<FootWall> = (0..2 + dice.of(5) as u32)
        .map(|k| {
            let (at, yaw) = (dice.spot(3.5), dice.between(0.0, PI));
            let half = (dice.between(0.8, 3.0), dice.between(0.12, 0.9));
            let vaultable = dice.of(10) < 7;
            FootWall {
                vaultable,
                ..piece(k, at, yaw, half)
            }
        })
        .collect();
    w.nav.set_foot_walls(walls.clone());
    w.apply_commands(0, &[SimCommand::SetAutoVault { enabled: true }]);
    let (a, r) = (dice.between(0.0, TAU), dice.between(10.0, 14.0));
    let from = (a.pcos() * r, a.psin() * r);
    let id = stand(&mut w, 0, SquadRole::LineInfantry, from, 0.0);
    steps(&mut w, 4);
    let errand = [Errand::Among, Errand::Among, Errand::Beyond, Errand::Home][dice.of(4)];
    let to = if errand == Errand::Among {
        dice.spot(3.0)
    } else {
        let (a, r) = (a + PI + dice.between(-1.0, 1.0), dice.between(10.0, 14.0));
        (a.pcos() * r, a.psin() * r)
    };
    (w, id, walls, errand, to, dice.of(4))
}

/// Among low walls that meet, cross and leave no room between them, a squad gets where it is
/// sent, or near it, and stands still there. It came down beyond the second wall, was sent back
/// over it, came down beyond the first, and hopped to and fro for the rest of the match; or it
/// was sent to a spot nobody has room at, and never gave up. Called home on top of a wall, it
/// found no way that began there, and pressed against the next wall instead of going home
/// (BUG-606).
#[test]
fn bug605_strewn_walls() {
    // These went wrong, of the first 24,000.
    let restless = [465, 4625, 10207, 10346, 10824, 11269, 19666];
    let never_home = [766, 5606, 5903, 12361, 12552, 22737];
    std::thread::scope(|s| {
        for seed in restless.into_iter().chain(never_home) {
            s.spawn(move || among_strewn_walls(seed));
        }
    });
}

fn among_strewn_walls(seed: u64) {
    let (mut w, id, walls, errand, to, wait) = strewn_walls(seed);
    let what = format!("{seed}: {errand:?} {to:?}");
    go(&mut w, id, to.0, to.1, None);
    let (mut hops, mut climbs, mut on_top, mut fidgets) = (0, false, 0, 0.0);
    let mut called = None;
    for k in 0..22 * SIM_TICK_HZ {
        let at = (w.squads[&id].x, w.squads[&id].z);
        on_top += usize::from(walls.iter().any(|p| p.contains(at.0, at.1, 0.0)));
        let now = errand == Errand::Home && called.is_none();
        if now && (on_top > wait || k == 60) {
            w.apply_commands(0, &[SimCommand::Retreat { squad_id: id }]);
            called = Some(at);
        }
        w.step();
        hops += usize::from(w.is_vaulting(id) && !climbs);
        climbs = w.is_vaulting(id);
        if k >= 19 * SIM_TICK_HZ {
            fidgets += gap(at, (w.squads[&id].x, w.squads[&id].z));
        }
    }
    let at = (w.squads[&id].x, w.squads[&id].z);
    match called {
        Some(from) => assert!(gap(from, at) > 12.0, "{what}: called {from:?}, at {at:?}"),
        None => {
            let near = if errand == Errand::Among { 5.0 } else { 1.0 };
            assert!(gap(at, to) < near, "{what}: it stands at {at:?}");
            assert!(fidgets < 0.3, "{what}: it still moves, {fidgets:.1} m");
            assert!(hops <= 3, "{what}: {hops} hops");
        }
    }
}

/// The corner between two low walls has no room for anybody: a squad sent there ends its way
/// beside them.
#[test]
fn bug605_nobody_is_sent_where_he_has_no_room() {
    let walls = [
        piece(1, (0.0, 0.0), 0.5, (3.0, 0.3)),
        piece(2, (0.0, 0.0), -0.5, (3.0, 0.3)),
    ];
    let (w, _) = over_walls(walls.to_vec());
    let to = (0.0, 0.55);
    assert!(w.nav.is_foot_wall_world(to.0, to.1));
    for from in [(-9.0, 7.0), (8.0, -9.0), (0.0, 12.0), (-12.0, 0.0)] {
        let way = w
            .nav
            .find_path_for(from.0, from.1, to.0, to.1, NavAgent::InfantryVaulting);
        let &(x, z) = way.last().expect("a way");
        assert!(
            !w.nav.is_blocked_world_for(x, z, NavAgent::Infantry),
            "from {from:?}: no room at {:?}",
            (x, z)
        );
        assert!(gap((x, z), to) < 5.0, "from {from:?}: {:?}", (x, z));
    }
}

/// A route may lead by a spot between two low walls that cross. A squad has no room there: it
/// goes over both and on along its way. It came back for the spot, and landed where it had come
/// from.
#[test]
fn bug605_beyond_two_walls_that_cross() {
    let quarter = std::f32::consts::FRAC_PI_2;
    let walls = [
        piece(1, (0.0, -0.36), -0.26, (2.65, 0.36)),
        piece(2, (0.8, 0.0), 2.61, (2.65, 0.36)),
        piece(100, (-2.5, 0.6), quarter, (2.0, 0.3)),
        piece(101, (1.6, 2.5), quarter, (2.0, 0.3)),
        piece(102, (1.6, -2.5), quarter, (2.0, 0.3)),
    ];
    for (from, spot, on) in [
        ((-1.4, -4.0), (-0.8, 0.44), (-1.0, 14.0)),
        ((-0.6, 5.0), (-0.8, 0.44), (-1.6, -14.0)),
    ] {
        let what = format!("from {from:?}");
        let (mut w, id) = over_walls(walls.to_vec());
        set_down(&mut w, id, from, 0.0);
        steps(&mut w, 8);
        let sq = w.squads.get_mut(&id).unwrap();
        sq.waypoints = vec![spot, on];
        sq.target_pos = Some(spot);
        let (hops, _) = hops_and_fidgets(&mut w, id, 10);
        assert!((1..=2).contains(&hops), "{what}: {hops} hops");
        let sq = &w.squads[&id];
        let at = (sq.x, sq.z);
        assert!(gap(at, on) < 1.0, "{what}: it stands at {at:?}");
    }
}

/// A finished wall of sandbags of player 0.
fn bags(id: u32, (x, z): (f32, f32), yaw: f32) -> FieldDefense {
    let max_hp = FieldDefenseKind::Sandbags.max_hp();
    FieldDefense {
        id,
        owner: 0,
        team: 0,
        faction: Faction::Soviet,
        kind: FieldDefenseKind::Sandbags,
        x,
        z,
        yaw,
        hp: max_hp,
        max_hp,
        build_progress: 1.0,
        build_time_secs: 0.0,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: BunkerUpgrade::None,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    }
}

/// Two walls of sandbags whose ends overlap, as two squads built them on Minsk Pocket, and a
/// point of a squad's way between the two. It hopped both, turned back for the point over the
/// one, and set out again over the other, for as long as its order stood.
#[test]
fn bug621_between_two_walls_of_sandbags_that_overlap() {
    for turned in [false, true] {
        let (mut w, id) = over_walls(Vec::new());
        // The walls stand about (-56.3, -104.1) there.
        w.field_defenses.push(bags(700, (-2.43, 0.08), -3.0995));
        w.field_defenses.push(bags(701, (-0.57, -0.04), 2.9672));
        let side = if turned { -1.0 } else { 1.0 };
        set_down(&mut w, id, (0.4, -4.0 * side), 0.0);
        steps(&mut w, 8);
        let on = (6.0, 20.0 * side);
        let sq = w.squads.get_mut(&id).unwrap();
        sq.waypoints = vec![(2.53, 0.02), on];
        sq.target_pos = Some((2.53, 0.02));
        // One hop takes it over both.
        let mut airborne = 0;
        for _ in 0..4 * SIM_TICK_HZ {
            w.step();
            airborne += u32::from(w.is_vaulting(id));
        }
        assert!(airborne < 12, "{turned}: {airborne} ticks in the air");
        let (hops, fidgets) = hops_and_fidgets(&mut w, id, 10);
        assert!(hops == 0, "{turned}: {hops} more hops");
        assert!(fidgets < 0.3, "{turned}: it still moves, {fidgets:.1} m");
        let at = (w.squads[&id].x, w.squads[&id].z);
        assert!(gap(at, on) < 1.0, "{turned}: it stands at {at:?}");
    }
}

/// Among walls of sandbags and low walls strewn round the origin a squad comes to rest where it
/// is sent. These hopped to and fro for good, of the first 24,000.
#[test]
fn bug621_strewn_sandbags() {
    use std::f32::consts::{PI, TAU};
    for seed in [18_506u64, 20_114, 23_460] {
        let mut dice = Dice(seed.wrapping_mul(0x517c_c1b7_2722_0a95) ^ 77);
        let walls: Vec<FootWall> = (0..dice.of(4) as u32)
            .map(|k| {
                let (at, yaw) = (dice.spot(4.0), dice.between(0.0, PI));
                let half = (dice.between(0.8, 3.0), dice.between(0.12, 0.9));
                piece(k, at, yaw, half)
            })
            .collect();
        let (mut w, id) = over_walls(walls);
        for k in 0..2 + dice.of(4) as u32 {
            let (at, yaw) = (dice.spot(5.0), dice.between(-PI, PI));
            w.field_defenses.push(bags(700 + k, at, yaw));
        }
        let (a, r) = (dice.between(0.0, TAU), dice.between(11.0, 15.0));
        set_down(&mut w, id, (a.pcos() * r, a.psin() * r), 0.0);
        steps(&mut w, 4);
        assert_eq!(dice.of(2), 0, "{seed}: sent among them");
        let to = dice.spot(4.0);
        go(&mut w, id, to.0, to.1, None);
        let (_, fidgets) = hops_and_fidgets(&mut w, id, 30);
        let at = (w.squads[&id].x, w.squads[&id].z);
        assert!(fidgets < 0.3, "{seed}: it still moves, {fidgets:.1} m");
        assert!(gap(at, to) < 5.0, "{seed}: it stands at {at:?}");
    }
}

/// A squad with Auto-Vault that is called home runs straight on over a wall of sandbags, and one
/// that is to walk round for a while still goes over them where no other way leads to its goal.
#[test]
fn bug621_the_bags_turn_nobody_away() {
    // Home is at the far end of the map from here.
    let (mut w, id) = over_walls(Vec::new());
    let home = (w.players[0].hq_x, w.players[0].hq_z);
    let far = home.0.phypot(home.1);
    let to_home = (home.0 / far, home.1 / far);
    let at = |d: f32| (to_home.0 * d, to_home.1 * d);
    set_down(&mut w, id, at(-6.0), 0.0);
    steps(&mut w, 8);
    let across = to_home.1.patan2(to_home.0) + std::f32::consts::FRAC_PI_2;
    w.field_defenses.push(bags(700, (0.0, 0.0), across));
    w.apply_commands(0, &[SimCommand::Retreat { squad_id: id }]);
    let mut aside: f32 = 0.0;
    for _ in 0..3 * SIM_TICK_HZ {
        w.step();
        let sq = &w.squads[&id];
        aside = aside.max((sq.x * to_home.1 - sq.z * to_home.0).abs());
    }
    let sq = &w.squads[&id];
    let gone = sq.x * to_home.0 + sq.z * to_home.1;
    assert!(sq.retreating, "still on its way home");
    assert!(gone > 5.0, "it is {gone:.1} m past the bags");
    assert!(aside < 1.5, "it ran {aside:.1} m round the bags");

    // A yard whose only gap is shut with sandbags.
    let mut walls = yard_walls((0.0, 0.0), 8.0, 3.0);
    for (k, wall) in walls.iter_mut().enumerate() {
        wall.entity_id = 100 + k as u32;
    }
    let (mut w, id) = over_walls(walls);
    w.field_defenses.push(bags(700, (0.0, -8.0), 0.0));
    set_down(&mut w, id, (0.0, -14.0), 0.0);
    steps(&mut w, 4);
    go(&mut w, id, 0.0, 3.0, None);
    w.m60.vault_ban.insert(id, 80);
    steps(&mut w, 9 * SIM_TICK_HZ as usize);
    let at = (w.squads[&id].x, w.squads[&id].z);
    assert!(gap(at, (0.0, 3.0)) < 1.0, "it stands at {at:?}");
}

/// Whatever leads a squad back over the wall it came from, it does not set out over it from the
/// same spot on the way to the same goal again and again: it walks round.
#[test]
fn bug621_nobody_hops_in_circles() {
    let (mut w, id) = over_walls(Vec::new());
    let circles =
        |w: &mut SimWorld, x: f32, goal: (f32, f32)| w.m60_hops_in_circles(id, (x, 5.0), goal);
    let (one, two) = ((0.0, 30.0), (9.0, 30.0));
    assert!(!circles(&mut w, 0.0, one) && !circles(&mut w, 4.0, one));
    assert!(!circles(&mut w, 0.4, two) && !circles(&mut w, 4.0, one));
    assert!(circles(&mut w, 4.6, one) && w.m60.vault_ban.contains_key(&id));
    assert!(!circles(&mut w, 4.6, one));
    // Another order in between, and the same goal is a new one.
    go(&mut w, id, one.0, one.1, None);
    assert!(!circles(&mut w, 4.6, one));
    go(&mut w, id, one.0, one.1, None);
    assert!(w.m60.hop_trails.contains_key(&id), "the same order again");
    go(&mut w, id, two.0, two.1, None);
    go(&mut w, id, one.0, one.1, None);
    assert!(!circles(&mut w, 4.6, one));
}

/// An order onto a wreck means the side of it that was clicked, and never one where the ground
/// is closed. The side the squad stood on decided, as it does for a fence.
#[test]
fn bug607_an_order_onto_a_wreck() {
    let mut w = bare(None);
    let end = |w: &SimWorld, from: (f32, f32), to: (f32, f32), agent| {
        let way = w.nav.find_path_for(from.0, from.1, to.0, to.1, agent);
        let walk = |(at, m): ((f32, f32), f32), p: &(f32, f32)| (*p, m + gap(at, *p));
        let (last, long) = way.iter().fold((from, 0.0), walk);
        (last, long / gap(from, last))
    };
    let wreck = piece(1, (0.0, 0.0), 0.15, (3.0, 1.4));
    let fence = FootWall {
        vaultable: true,
        ..piece(2, (20.0, 0.0), 0.0, (3.0, 0.15))
    };
    w.nav.set_foot_walls(vec![wreck, fence]);
    for agent in [NavAgent::Infantry, NavAgent::InfantryVaulting] {
        for from in [(-15.0, -9.0), (-15.0, 9.0), (16.0, -7.0), (3.0, 12.0)] {
            for side in [1.0f32, -1.0] {
                let to = wreck.world(1.2, side);
                let (at, _) = end(&w, from, to, agent);
                let (_, across) = wreck.local(at.0, at.1);
                assert!(
                    across * side > 1.4 && gap(at, to) < 1.6,
                    "{agent:?} from {from:?} to {to:?}: {at:?}"
                );
            }
            // In front of a fence, whichever way the click fell.
            for beyond in [0.2, -0.2] {
                let (at, _) = end(&w, from, (20.0, beyond), agent);
                assert!(at.1 * from.1 > 0.0, "{agent:?} from {from:?}: {at:?}");
            }
        }
    }
    // A wood along the one side of it, wide open round the far end.
    w.nav.set_obstacle_rect(30.0, -12.0, 90.0, 11.5, 0.0, true);
    for agent in [NavAgent::Infantry, NavAgent::InfantryVaulting] {
        for from in [(-15.0, 9.0), (9.0, 6.0), (-30.0, 2.0)] {
            for side in [1.0f32, 0.2, -0.2, -1.0] {
                let to = wreck.world(1.2, side);
                let (at, round) = end(&w, from, to, agent);
                let what = format!("{agent:?} from {from:?} to {to:?}: {at:?}");
                assert!(at.1 > 0.0 && gap(at, to) < 3.5, "{what}");
                assert!(round < 1.3, "{what}, {round:.1} times as long");
            }
        }
    }
}

// ---- squads -------------------------------------------------------------------------------------------

/// The last of four squads sent to one spot walks straight up to it. It swung two metres out
/// round the other three and back. One that stands half way is still gone round.
#[test]
fn bug563_straight_up_to_a_spot_others_stand_on() {
    let widest = |others: &[(f32, f32)]| {
        let mut w = bare(None);
        for &at in others {
            stand(&mut w, 1, SquadRole::LineInfantry, at, 0.0);
        }
        let id = stand(&mut w, 1, SquadRole::LineInfantry, (0.0, -16.0), 0.0);
        steps(&mut w, 2);
        go(&mut w, id, 0.0, 10.0, None);
        let mut widest = 0.0f32;
        for _ in 0..20 * SIM_TICK_HZ {
            w.step();
            let sq = &w.squads[&id];
            if sq.target_pos.is_some() {
                widest = widest.max(sq.x.abs());
            }
        }
        let sq = &w.squads[&id];
        assert!(gap((sq.x, sq.z), (0.0, 10.0)) < 3.0, "{others:?}");
        widest
    };
    let at_the_goal = widest(&[(0.0, 10.0), (0.6, 11.0), (-0.6, 11.0)]);
    assert!(at_the_goal < 0.8, "{at_the_goal:.2} m off the straight way");
    let half_way = widest(&[(0.0, -3.0)]);
    assert!(half_way > 1.0, "straight through a squad: {half_way:.2} m");
}

/// Every search for a route from a spot fences and houses shut in comes to an end. One spot on
/// The Steppes, between a house and a fence, sent the planner from itself to itself for good.
#[test]
fn live_bug564_every_search_from_a_pocket_ends() {
    let Some(lv) = combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let w = live_world(&lv, "8p_coh2_thesteppes_frontline", 42, |_| {
        Faction::British
    });
    let mut spots = 0;
    // Half a metre apart, round that house.
    for k in 0..80 * 80 {
        let step = |k: i32| k as f32 * 0.5 + 0.3;
        let at = (96.0 + step(k % 80), 2.0 + step(k / 80));
        if w.nav.is_blocked_world_for(at.0, at.1, NavAgent::Infantry)
            || w.nav.leads_somewhere(at.0, at.1)
        {
            continue;
        }
        spots += 1;
        for (dx, dz) in [
            (5.0, 0.0),
            (-5.0, 0.0),
            (0.0, 5.0),
            (0.0, -5.0),
            (-60.0, 20.0),
        ] {
            for foot in [NavAgent::Infantry, NavAgent::InfantryVaulting] {
                let to = (at.0 + dx, at.1 + dz);
                let way = w.nav.find_path_for(at.0, at.1, to.0, to.1, foot);
                assert!(!way.is_empty(), "{at:?} to {to:?}");
            }
        }
    }
    assert!(spots > 0, "no pocket left there");
}

// ---- out of doors ----------------------------------------------------------------------------------------

/// The squad has just come out: its men stand shoulder to shoulder, on open ground no wall and
/// no house keeps them from.
fn come_out_together(w: &SimWorld, id: SquadId, what: &str) {
    let sq = &w.squads[&id];
    let middle = (sq.x, sq.z);
    let now = men(w, id);
    for (i, p) in now.iter().enumerate() {
        let far = gap(*p, middle);
        assert!(
            far < 1.9,
            "{what}: man {i} came out {far:.1} m from the others"
        );
        assert!(
            !w.nav.is_foot_wall_world(p.0, p.1),
            "{what}: man {i} is in a wall"
        );
        assert!(
            !w.nav.foot_wall_crossed_pad(middle, *p, false, 0.0),
            "{what}: man {i} is behind a wall"
        );
        for h in w.world_buildings.iter().map(HouseBox::of) {
            assert!(!h.holds(*p), "{what}: man {i} is in the house");
            assert!(!h.hit_by(middle, *p), "{what}: man {i} is behind the house");
        }
        for q in &now[..i] {
            assert!(gap(*p, *q) > 0.4, "{what}: two men on one spot");
        }
    }
}

/// A squad leaves a house by a narrow lane between it and a fence. Its men came out as they had
/// stood behind the windows, about the door instead of the middle of the house: beyond the
/// fence, in the fence, or in the house again, which put them out on its other side.
#[test]
fn bug588_men_step_out_of_the_door() {
    for (half, lane) in [((4.0, 3.0), 1.9), ((5.2, 2.3), 2.4), ((3.0, 4.2), 1.7)] {
        for role in [SquadRole::LineInfantry, SquadRole::MachineGun] {
            for to in [(0.0, 24.0), (24.0, 3.0), (-3.0, -24.0), (-24.0, 0.0)] {
                let what = format!("{role:?} out of {half:?} to {to:?}");
                let mut w = bare(None);
                put_house(&mut w, (0.0, 0.0), half);
                // Open at one corner.
                let quarter = std::f32::consts::FRAC_PI_2;
                let (x, z) = (half.0 + lane, half.1 + lane);
                w.nav.set_foot_walls(vec![
                    piece(1, (0.0, z), 0.0, (x, 0.15)),
                    piece(2, (0.0, -z), 0.0, (x, 0.15)),
                    piece(3, (x, -0.5), quarter, (z - 0.5, 0.15)),
                    piece(4, (-x, 1.5), quarter, (z - 1.5, 0.15)),
                ]);
                let bid = w.world_buildings[0].id;
                let id = stand(&mut w, 1, role, (0.0, 12.0), 0.0);
                assert!(w.enter_garrison(id, bid), "{what}: it does not get in");
                steps(&mut w, 16);
                go(&mut w, id, to.0, to.1, None);
                assert!(w.squads[&id].garrisoned_in.is_none(), "{what}: it stays in");
                come_out_together(&w, id, &what);
                // ... and they all get there.
                steps(&mut w, 25 * SIM_TICK_HZ as usize);
                for p in men(&w, id) {
                    assert!(gap(p, to) < 6.0, "{what}: a man is left at {p:?}");
                }
            }
        }
    }
}

/// A squad climbs out behind its car, or beside it where a house stands right behind. It used
/// to be put three metres behind the middle of it, whatever was there.
#[test]
fn bug588_out_of_a_car() {
    // (where the house is, seen from the car)
    for behind in [None, Some((0.0, -7.0)), Some((-6.0, -2.0))] {
        for yaw in [0.0f32, 0.8, 1.6, 3.0] {
            for wrecked in [false, true] {
                let what = format!("house at {behind:?}, car looks {yaw}, wrecked {wrecked}");
                let mut w = bare(None);
                let car = stand(&mut w, 0, SquadRole::ScoutVehicle, (0.0, 0.0), yaw);
                if let Some(o) = behind {
                    let at = crate::formation::rotate_local(o, yaw);
                    put_house(&mut w, at, (3.0, 3.0));
                }
                let id = stand(&mut w, 0, SquadRole::LineInfantry, (6.0, 6.0), 0.0);
                let order = SimCommand::BoardTransport {
                    squad_id: id,
                    transport_id: car,
                };
                w.apply_commands(0, &[order]);
                for _ in 0..12 * SIM_TICK_HZ {
                    w.step();
                }
                assert_eq!(
                    w.squads[&id].boarded_in,
                    Some(car),
                    "{what}: it does not get in"
                );
                let hull = w.m85_hull_of(&w.squads[&car]);
                w.unload_transport(car, wrecked);
                assert_eq!(w.squads[&id].boarded_in, None, "{what}");
                come_out_together(&w, id, &what);
                for p in men(&w, id) {
                    assert!(!hull.clips(p.0, p.1, 0.4), "{what}: a man is in the car");
                    let near = hull.clips(p.0, p.1, 3.2);
                    assert!(near, "{what}: a man came out far from it at {p:?}");
                }
            }
        }
    }
}

/// A man is shut in by fences on ground from where the planner leads him to the middle of a cell
/// and no farther. He climbs: he used to set off for the fence, and to be sent back a step later.
#[test]
fn bug589_a_man_climbs_out_of_a_larger_yard() {
    for (half, vaultable) in [
        (2.5, true),
        (3.3, true),
        (4.0, true),
        (5.0, true),
        // BUG-613: his own side is more than a pocket, and it called him back off the fence.
        (7.0, true),
        (9.0, true),
        (4.0, false),
    ] {
        for at in [(0.4, 0.3), (-1.3, 1.1), (0.2, -1.6), (1.4, 1.5)] {
            let mut w = bare(None);
            let mut walls = yard_walls((0.0, 0.0), half, 0.0);
            for wall in &mut walls {
                wall.vaultable = vaultable;
            }
            w.nav.set_foot_walls(walls);
            let id = grenadiers(&mut w, (0.0, half + 9.0));
            let back = way_back(&mut w, id, at, 16);
            let what = format!("yard of {half} m, vaultable {vaultable}, from {at:?}");
            assert_eq!(
                back.secs().is_some(),
                vaultable,
                "{what}: {:?}",
                back.track.last()
            );
            assert!(back.turns() <= 1, "{what}: {} about turns", back.turns());
        }
    }
}

/// BUG-613: a squad that went over a fence into a yard shut all round gets home from there, with
/// Auto-Vault on or off, however large the yard. Its retreat ended at the fence, as if the yard
/// were home.
#[test]
fn bug613_a_squad_retreats_out_of_a_fenced_yard() {
    for half in [4.0f32, 6.0, 9.0, 14.0] {
        for (auto, vaultable) in [(true, true), (false, true), (true, false)] {
            let what = format!("yard of {half} m, Auto-Vault {auto}, vaultable {vaultable}");
            let mut w = bare(None);
            let mut walls = yard_walls((0.0, 0.0), half, 0.0);
            for wall in &mut walls {
                wall.vaultable = vaultable;
            }
            w.nav.set_foot_walls(walls);
            w.apply_commands(0, &[SimCommand::SetAutoVault { enabled: auto }]);
            let id = stand(&mut w, 0, SquadRole::LineInfantry, (0.5, 0.5), 0.0);
            steps(&mut w, 8);
            // It may have just been told to walk round walls for a while.
            if half == 9.0 {
                w.m60.vault_ban.insert(id, 80);
            }
            w.apply_commands(0, &[SimCommand::Retreat { squad_id: id }]);
            let (mut out, mut hop, mut longest) = (None, 0, 0);
            for tick in 0..60 * SIM_TICK_HZ {
                w.step();
                hop = if w.is_vaulting(id) { hop + 1 } else { 0 };
                longest = longest.max(hop);
                let sq = &w.squads[&id];
                if out.is_none() && sq.x.abs().max(sq.z.abs()) > half + 0.5 {
                    out = Some(tick / SIM_TICK_HZ);
                }
                if !sq.retreating {
                    break;
                }
            }
            assert_eq!(
                out.is_some_and(|secs| secs < 12),
                vaultable,
                "{what}: over the fence after {out:?} s"
            );
            assert_eq!(longest >= 4, vaultable, "{what}: {longest} ticks of a hop");
            steps(&mut w, 8 * SIM_TICK_HZ as usize);
            let (sq, hq) = (&w.squads[&id], (w.players[0].hq_x, w.players[0].hq_z));
            let left = gap((sq.x, sq.z), hq);
            assert_eq!(left < 32.0, vaultable, "{what}: {left:.0} m from home");
            assert!(w.m60.hops_home.is_empty());
            if vaultable {
                let far = men(&w, id)
                    .iter()
                    .map(|&m| gap(m, (sq.x, sq.z)))
                    .fold(0.0f32, f32::max);
                assert!(far < 10.0, "{what}: a man {far:.0} m from his squad");
            }
        }
    }
}

// ---- vehicles ------------------------------------------------------------------------------------------

/// Four men mend a tank that stands beside a house: each has his place along the hull, none in
/// the house, and there they stay. The places were dealt out anew every tick, some of them in
/// the house, and a squad whose nearest spot lay in it dropped its order on the way.
#[test]
fn bug592_who_mends_a_tank_keeps_his_place() {
    for (k, room) in (0..6).flat_map(|k| [0.6, 1.0, 1.6, 2.4, 3.2].map(|room| (k, room))) {
        let mut w = bare(None);
        let yaw = k as f32 * std::f32::consts::FRAC_PI_6;
        let tank = stand(&mut w, 0, SquadRole::LightTank, (0.0, 0.0), yaw);
        let (wide, long) = w.vehicle_hull_half(&w.squads[&tank]);
        let half = (4.0, 5.0);
        let reach = wide * yaw.pcos().abs() + long * yaw.psin().abs();
        put_house(&mut w, (reach + room + half.0, 0.0), half);
        for (z, side) in [(-9.0, "before"), (0.0, "beside"), (9.0, "behind")] {
            let at = format!("{room} m beside it, at {k}/12, from {side}");
            let mut w = w.clone();
            let crew = stand(&mut w, 0, SquadRole::Pioneer, (reach + 0.5 * room, z), 0.0);
            w.apply_commands(
                0,
                &[SimCommand::RepairVehicle {
                    squad_id: crew,
                    target_squad_id: tank,
                }],
            );
            let hurt = |w: &mut SimWorld| {
                w.squads.get_mut(&tank).unwrap().current_model_hp = 100.0;
                w.step();
            };
            (0..14 * SIM_TICK_HZ).for_each(|_| hurt(&mut w));
            let (stood, middle) = (men(&w, crew), (w.squads[&crew].x, w.squads[&crew].z));
            let shape = w.vehicle_work_shape(&w.squads[&tank]);
            let house = HouseBox::of(&w.world_buildings[0]);
            for (i, &p) in stood.iter().enumerate() {
                let off = shape.rim_distance(p.0, p.1);
                assert!(
                    off < 0.8,
                    "{at}: man {i} at {p:?}, {off:.2} m from the hull"
                );
                assert!(!house.holds(p), "{at}: man {i} in the house");
            }
            for _ in 0..20 * SIM_TICK_HZ {
                hurt(&mut w);
                let sq = &w.squads[&crew];
                assert!(
                    gap((sq.x, sq.z), middle) < 0.01,
                    "{at}: their middle trembles"
                );
                for (i, (now, was)) in men(&w, crew).iter().zip(&stood).enumerate() {
                    assert!(
                        gap(*now, *was) < 0.05,
                        "{at}: man {i} from {was:?} to {now:?}"
                    );
                }
            }
        }
    }
}

/// Vehicles roll to a stop at the end of their way. They were put on the goal from up to a
/// metre short of it at full speed, and a car from two metres beside it as it went past. One
/// sent a step back turned right round for it, and was put there in the end as well.
#[test]
fn bug585_vehicles_roll_to_a_stop() {
    for role in [
        SquadRole::ScoutVehicle,
        SquadRole::Halftrack,
        SquadRole::AssaultGun,
        SquadRole::LightTank,
        SquadRole::TankDestroyer,
    ] {
        for (dist, k) in [2.0, 3.0, 12.0]
            .iter()
            .flat_map(|d| (0..8).map(move |k| (*d, k)))
        {
            let mut w = bare(None);
            let id = stand(&mut w, 0, role, (0.0, 0.0), 0.0);
            steps(&mut w, 8);
            let (s, c) = (k as f32 * std::f32::consts::TAU / 8.0).psin_cos();
            let goal = (dist * s, dist * c);
            let at = format!("{role:?}, {dist} m at {k}/8");
            go(&mut w, id, goal.0, goal.1, None);
            // How fast it went when it stopped.
            let mut last = 0.0;
            for tick in 0.. {
                let sq = &w.squads[&id];
                if sq.target_pos.is_none() {
                    break;
                }
                assert!(tick < 14 * SIM_TICK_HZ, "{at}: still on its way");
                let was = (sq.x, sq.z, sq.cur_speed);
                w.step();
                let sq = &w.squads[&id];
                let step = gap((sq.x, sq.z), (was.0, was.1));
                let pace = was.2.max(sq.cur_speed) * SIM_DT;
                assert!(
                    step < pace + 0.12,
                    "{at}: {step:.2} m at once, not {pace:.2}"
                );
                if step > 0.0 {
                    last = step / SIM_DT;
                }
            }
            assert!(last < 2.0, "{at}: it stopped dead at {last:.1} m/s");
            let sq = &w.squads[&id];
            let off = gap((sq.x, sq.z), goal);
            // A car has no room to turn to a spot by its side.
            let near = if sq.uses_wheeled_drive() && dist < 2.5 {
                1.3
            } else {
                0.7
            };
            assert!(off < near, "{at}: {off:.2} m off its goal");
            if k == 4 && dist < 2.5 {
                assert!(sq.facing_yaw.abs() < 0.1, "{at}: it turned round");
            }
        }
    }
}

/// What became of a squad while a vehicle was about.
#[derive(Debug, Default)]
struct Seen {
    /// The most (m) a man was moved in a tick by anything but his own legs, and the vehicle
    /// by anything but its engine.
    shoved: f32,
    slid: f32,
    /// How often a man was within a hand of the hull.
    clipped: usize,
    /// How far (m) each man got from where he stood ...
    went: Vec<f32>,
    /// ... and when (tick) the last one was back there.
    back: usize,
    /// The farthest (m) a man got from the middle of his squad.
    strung: f32,
    /// The most often one of the men turned about.
    turns: usize,
}

/// `id` for `ticks` ticks while the vehicle `car` is about; nobody falls.
fn watch(w: &mut SimWorld, id: SquadId, car: SquadId, ticks: usize) -> Seen {
    let home = men(w, id);
    let mut last = vec![(0.0f32, 0.0f32); home.len()];
    let mut turns = vec![0; home.len()];
    let mut seen = Seen {
        went: vec![0.0; home.len()],
        ..Seen::default()
    };
    for tick in 0..ticks {
        let was = men(w, id);
        let car_was = (w.squads[&car].x, w.squads[&car].z);
        w.step();
        let now = men(w, id);
        assert_eq!(now.len(), home.len(), "a man fell");
        let hull = w.m85_hull_of(&w.squads[&car]);
        let (s, c) = w.squads[&car].facing_yaw.psin_cos();
        let moved = (w.squads[&car].x - car_was.0, w.squads[&car].z - car_was.1);
        seen.slid = seen.slid.max((moved.0 * c - moved.1 * s).abs());
        for i in 0..now.len() {
            let step = (now[i].0 - was[i].0, now[i].1 - was[i].1);
            seen.shoved = seen.shoved.max(gap(step, w.squads[&id].gait.steps[i]));
            seen.clipped += usize::from(hull.clips(now[i].0, now[i].1, 0.3));
            let off = gap(now[i], home[i]);
            seen.went[i] = seen.went[i].max(off);
            if off > 0.15 {
                seen.back = tick;
            }
            let sq = &w.squads[&id];
            seen.strung = seen.strung.max(gap(now[i], (sq.x, sq.z)));
            if step.0.phypot(step.1) > 0.05 {
                turns[i] += usize::from(step.0 * last[i].0 + step.1 * last[i].1 < 0.0);
                last[i] = step;
            }
        }
    }
    seen.turns = turns.into_iter().max().unwrap_or(0);
    seen
}

/// A vehicle drives through a squad that stands: who is in its way steps out of it and back,
/// on his own legs, and nobody else stirs. The squad used to be pushed aside as one block.
#[test]
fn bug586_men_make_way_one_by_one() {
    for role in [
        SquadRole::ScoutVehicle,
        SquadRole::LightTank,
        SquadRole::TankDestroyer,
    ] {
        for (yaw, lane) in [0.0, 1.6]
            .into_iter()
            .flat_map(|y| [-3.0, -1.5, 0.0, 1.0, 2.5].map(move |l| (y, l)))
        {
            let at = format!("{role:?} at {lane}, squad facing {yaw}");
            let mut w = bare(None);
            let id = stand(&mut w, 1, SquadRole::LineInfantry, (0.0, 0.0), yaw);
            steps(&mut w, 16);
            let car = stand(&mut w, 1, role, (lane, -30.0), 0.0);
            let home = men(&w, id);
            let middle = (w.squads[&id].x, w.squads[&id].z);
            let wide = w.vehicle_hull_half(&w.squads[&car]).0;
            go(&mut w, car, lane, 30.0, None);
            let seen = watch(&mut w, id, car, 160);
            assert!(seen.shoved < 0.01, "{at}: shoved {:.2} m", seen.shoved);
            assert!(seen.slid < 0.01, "{at}: it slid {:.2} m", seen.slid);
            assert_eq!(seen.clipped, 0, "{at}: too near the hull");
            assert!(seen.turns <= 2, "{at}: to and fro: {} turns", seen.turns);
            let sq = &w.squads[&id];
            let off = gap(middle, (sq.x, sq.z));
            assert!(off < 0.05, "{at}: the squad's middle went {off:.2} m");
            for (i, home) in home.iter().enumerate() {
                let went = seen.went[i];
                let clear = (home.0 - lane).abs() > wide + 1.0;
                assert!(
                    went < if clear { 0.1 } else { 3.2 },
                    "{at}: man {i} went {went:.1} m"
                );
            }
            assert!(seen.back < 110, "{at}: back only at tick {}", seen.back);
        }
    }
}

/// The way of a vehicle as the men foresee it is the one it drives, round every bend and up to
/// its goal.
#[test]
fn bug586_men_foresee_where_a_vehicle_will_be() {
    for role in [
        SquadRole::ScoutVehicle,
        SquadRole::Halftrack,
        SquadRole::LightTank,
        SquadRole::TankDestroyer,
        SquadRole::RocketArtillery,
    ] {
        for (dist, k) in [3.0, 9.0, 16.0, 30.0]
            .iter()
            .flat_map(|d| (0..8).map(move |k| (*d, k)))
        {
            for back in [false, true] {
                let mut w = bare(None);
                let id = stand(&mut w, 0, role, (0.0, 0.0), 0.0);
                steps(&mut w, 8);
                let (x, z) = (k as f32 * std::f32::consts::TAU / 8.0).psin_cos();
                let (x, z) = (dist * x, dist * z);
                if back {
                    w.apply_commands(0, &[SimCommand::ReverseMove { squad_id: id, x, z }]);
                } else {
                    go(&mut w, id, x, z, None);
                }
                for round in 0..6 {
                    w.step();
                    let course = crate::movement::giving_way::course(&w.squads[&id]);
                    for (n, (at, _)) in course.iter().enumerate().skip(1) {
                        w.step();
                        let sq = &w.squads[&id];
                        if sq.target_pos.is_none() {
                            // There, or the guard stopped it: it gets no nearer to its goal.
                            break;
                        }
                        let off = gap(*at, (sq.x, sq.z));
                        assert!(
                            off < 0.5,
                            "{role:?} to {dist} m at {k}/8, backwards {back}: {off:.1} m off \
                             where it was to be after {n} ticks (round {round})"
                        );
                    }
                }
            }
        }
    }
}

/// Nobody stirs for a vehicle that stops before it gets to him, or turns off.
#[test]
fn bug586_the_way_of_a_vehicle_is_its_route() {
    let mut w = bare(None);
    let id = stand(&mut w, 1, SquadRole::LineInfantry, (0.0, 0.0), 0.0);
    steps(&mut w, 16);
    let car = stand(&mut w, 1, SquadRole::LightTank, (0.0, -30.0), 0.0);
    go(&mut w, car, 0.0, -8.0, None);
    let seen = watch(&mut w, id, car, 100);
    let went = seen.went.iter().fold(0.0f32, |a, b| a.max(*b));
    assert!(
        went < 0.1,
        "a man went {went:.1} m for a tank that stops before him"
    );
    assert!(w.squads[&car].z > -9.0, "it never got there");
}

/// A squad on the march and a vehicle whose ways cross, or are the same: those who are not
/// across in time wait at the edge, and all go on together.
#[test]
fn bug586_a_squad_on_the_march_lets_a_vehicle_by() {
    for role in [SquadRole::ScoutVehicle, SquadRole::LightTank] {
        for (name, from, to) in [
            ("across", (-12.0, 0.0), (12.0, 0.0)),
            ("across, late", (-6.0, 0.0), (18.0, 0.0)),
            ("across, early", (-18.0, 0.0), (6.0, 0.0)),
            ("the same way", (0.0, -20.0), (0.0, 20.0)),
            ("the same way, beside it", (1.5, -20.0), (1.5, 20.0)),
            ("the other way", (0.5, 20.0), (0.5, -20.0)),
            ("aslant", (-8.0, -10.0), (8.0, 14.0)),
            ("aslant, towards it", (-8.0, 14.0), (8.0, -10.0)),
        ] {
            let at = format!("{role:?}, {name}");
            let mut w = bare(None);
            let id = stand(&mut w, 1, SquadRole::LineInfantry, from, 0.0);
            steps(&mut w, 16);
            let car = stand(&mut w, 1, role, (0.0, -34.0), 0.0);
            go(&mut w, id, to.0, to.1, None);
            go(&mut w, car, 0.0, 34.0, None);
            let seen = watch(&mut w, id, car, 260);
            assert!(seen.shoved < 0.01, "{at}: shoved {:.2} m", seen.shoved);
            assert!(seen.slid < 0.01, "{at}: it slid {:.2} m", seen.slid);
            assert_eq!(seen.clipped, 0, "{at}: too near the hull");
            assert!(
                seen.strung < 11.0,
                "{at}: strung out over {:.1} m",
                seen.strung
            );
            assert!(seen.turns <= 3, "{at}: to and fro: {} turns", seen.turns);
            let sq = &w.squads[&id];
            assert!(gap((sq.x, sq.z), to) < 1.0, "{at}: it never got there");
            for p in men(&w, id) {
                assert!(gap(p, to) < 5.0, "{at}: a man stayed behind at {p:?}");
            }
        }
    }
}

/// A vehicle that stands is a thing to walk round: nobody takes his place in it, and it stays
/// where it is when a squad comes by. Men used to stand and walk inside their own side's hulls.
#[test]
fn bug587_nobody_stands_in_a_parked_vehicle() {
    let roles = [
        SquadRole::ScoutVehicle,
        SquadRole::Halftrack,
        SquadRole::LightTank,
        SquadRole::TankDestroyer,
    ];
    let clear = |w: &SimWorld, id: SquadId, car: SquadId, at: &str| {
        let hull = w.m85_hull_of(&w.squads[&car]);
        let now = men(w, id);
        for (i, p) in now.iter().enumerate() {
            assert!(
                !hull.clips(p.0, p.1, 0.4),
                "{at}: man {i} stands in it at {p:?}"
            );
            for q in &now[..i] {
                assert!(gap(*p, *q) > 0.5, "{at}: two men on one spot at {p:?}");
            }
        }
        let sq = &w.squads[&id];
        for (i, o) in sq.slot_goal_offsets.iter().take(now.len()).enumerate() {
            let p = (sq.x + o.0, sq.z + o.1);
            assert!(
                !hull.clips(p.0, p.1, 0.4),
                "{at}: man {i} belongs in it, at {p:?}"
            );
        }
    };
    for role in roles {
        // It drives into the middle of them, or beside it, and stops there; or backs away.
        for (name, from, to, back) in [
            ("parks among them", (0.0, -25.0), (0.0, 0.0), false),
            ("parks beside them", (4.0, -25.0), (4.0, 0.0), false),
            ("backs away", (0.0, -5.0), (0.0, -30.0), true),
        ] {
            let at = format!("{role:?} {name}");
            let mut w = bare(None);
            let id = stand(&mut w, 1, SquadRole::LineInfantry, (0.0, 0.0), 0.0);
            steps(&mut w, 16);
            let car = stand(&mut w, 1, role, from, 0.0);
            if back {
                let order = SimCommand::ReverseMove {
                    squad_id: car,
                    x: to.0,
                    z: to.1,
                };
                w.apply_commands(1, &[order]);
            } else {
                go(&mut w, car, to.0, to.1, None);
            }
            let seen = watch(&mut w, id, car, 240);
            assert!(seen.slid < 0.01, "{at}: it slid {:.2} m", seen.slid);
            assert_eq!(seen.clipped, 0, "{at}: too near the hull");
            clear(&w, id, car, &at);
        }
        // They walk past it, along it, and to where it stands.
        for (name, yaw, to) in [
            ("past", 0.0, (0.0, 16.0)),
            ("past, broadside", 1.57, (0.0, 16.0)),
            ("along its side", 0.0, (3.0, 16.0)),
            ("up to it", 0.0, (0.0, 0.0)),
        ] {
            let at = format!("{role:?} stands, {name}");
            let mut w = bare(None);
            let car = stand(&mut w, 1, role, (0.0, 0.0), yaw);
            let id = stand(&mut w, 1, SquadRole::LineInfantry, (0.0, -16.0), 0.0);
            steps(&mut w, 16);
            let stood = (w.squads[&car].x, w.squads[&car].z);
            go(&mut w, id, to.0, to.1, None);
            let seen = watch(&mut w, id, car, 200);
            assert_eq!(seen.clipped, 0, "{at}: too near the hull");
            assert!(seen.shoved < 0.01, "{at}: shoved {:.2} m", seen.shoved);
            let sq = &w.squads[&id];
            assert!(gap((sq.x, sq.z), to) < 5.5, "{at}: they never got there");
            let off = gap(stood, (w.squads[&car].x, w.squads[&car].z));
            assert!(off < 0.01, "{at}: they pushed it {off:.2} m");
            clear(&w, id, car, &at);
        }
    }
}

/// Two squads and two vehicles of one side, sent about in the open again and again.
fn traffic(seed: u64) -> Traffic {
    let mut dice = Dice(seed);
    let mut w = bare(None);
    let cars = [
        SquadRole::ScoutVehicle,
        SquadRole::Halftrack,
        SquadRole::LightTank,
        SquadRole::AssaultGun,
        SquadRole::TankDestroyer,
    ];
    let mut all = Vec::new();
    for k in 0..4 {
        let role = if k < 2 {
            SquadRole::LineInfantry
        } else {
            cars[dice.of(cars.len())]
        };
        // Each in its own corner.
        let corner = ([-20.0, 20.0][k % 2], [-20.0, 20.0][k / 2]);
        let off = dice.spot(8.0);
        let at = (corner.0 + off.0, corner.1 + off.1);
        let yaw = dice.between(-3.0, 3.0);
        all.push((stand(&mut w, 1, role, at, yaw), 16));
    }
    steps(&mut w, 16);
    let mut seen = Traffic::default();
    let mut left = [[0usize; 8]; 2];
    let mut held = [0usize; 2];
    for tick in 16..16 + 40 * SIM_TICK_HZ as usize {
        for (id, due) in &mut all {
            if tick >= *due {
                let to = dice.spot(28.0);
                go(&mut w, *id, to.0, to.1, None);
                *due = tick + dice.between(3.0, 9.0) as usize * SIM_TICK_HZ as usize;
            }
        }
        let squads = [all[0].0, all[1].0];
        let was = squads.map(|id| (men(&w, id), (w.squads[&id].x, w.squads[&id].z)));
        let cars_were = [all[2].0, all[3].0].map(|id| (w.squads[&id].x, w.squads[&id].z));
        w.step();
        for (n, id) in squads.into_iter().enumerate() {
            let sq = &w.squads[&id];
            let c = (sq.x, sq.z);
            let marched = gap(c, was[n].1);
            held[n] = if sq.target_pos.is_some() && marched < 0.05 {
                held[n] + 1
            } else {
                0
            };
            seen.held = seen.held.max(held[n]);
            for (i, p) in men(&w, id).into_iter().enumerate() {
                let step = (p.0 - was[n].0[i].0, p.1 - was[n].0[i].1);
                seen.shoved = seen.shoved.max(gap(step, sq.gait.steps[i]));
                let off = gap(p, c);
                seen.strung = seen.strung.max(off);
                // He stands, and his squad is gone or goes.
                let stands = step.0.phypot(step.1) < 0.06 && (marched > 0.1 || off > 5.0);
                left[n][i] = if stands { left[n][i] + 1 } else { 0 };
                seen.left = seen.left.max(left[n][i]);
                for car in [all[2].0, all[3].0] {
                    let hull = w.m85_hull_of(&w.squads[&car]);
                    seen.clipped += usize::from(hull.clips(p.0, p.1, 0.3));
                }
            }
        }
        for (k, car) in [all[2].0, all[3].0].into_iter().enumerate() {
            let sq = &w.squads[&car];
            let (s, c) = sq.facing_yaw.psin_cos();
            let moved = (sq.x - cars_were[k].0, sq.z - cars_were[k].1);
            seen.slid = seen.slid.max((moved.0 * c - moved.1 * s).abs());
        }
    }
    seen
}

/// What came of it.
#[derive(Debug, Default, Clone, Copy)]
struct Traffic {
    /// The longest (ticks) a man stood while his squad left him ...
    left: usize,
    /// ... and a squad with an order to go.
    held: usize,
    /// The farthest (m) a man got from the middle of his squad.
    strung: f32,
    /// The most (m) a man was moved in a tick by anything but his own legs.
    shoved: f32,
    /// How often a man was within a hand of a hull, and how far (m) one slid sideways.
    clipped: usize,
    slid: f32,
}

/// Sixty worlds with two squads and two vehicles on the move: nobody is shoved, left standing
/// for long or strung out, and next to nobody comes too near a hull.
#[test]
fn bug586_traffic() {
    let run = |k: u64| {
        (0..60)
            .filter(|i| i % 6 == k)
            .map(|i| (i, traffic(i)))
            .collect()
    };
    let all: Vec<(u64, Traffic)> = std::thread::scope(|s| {
        let start = |k: u64| {
            // A world is too big for the stack a thread usually gets.
            let big = std::thread::Builder::new().stack_size(64 << 20);
            big.spawn_scoped(s, move || -> Vec<(u64, Traffic)> { run(k) })
                .unwrap()
        };
        let jobs: Vec<_> = (0..6).map(start).collect();
        jobs.into_iter().flat_map(|j| j.join().unwrap()).collect()
    });
    for (seed, t) in &all {
        assert!(t.shoved < 0.01, "world {seed}: {t:?}");
        assert!(t.left < 24, "world {seed}: {t:?}");
        assert!(t.held < 40, "world {seed}: {t:?}");
        assert!(t.strung < 15.0, "world {seed}: {t:?}");
    }
    let clipped: usize = all.iter().map(|(_, t)| t.clipped).sum();
    assert!(clipped < 120, "{clipped} man-ticks within a hand of a hull");
}

/// Who has nothing to do with a vehicle takes no notice of it: a squad on its way 14 m beside
/// the lane of one, or behind one that drives off, walks as it would without it.
#[test]
fn bug586_nobody_minds_a_vehicle_that_is_not_in_his_way() {
    for (name, from, to, car_to) in [
        ("beside it", (14.0, -20.0), (14.0, 10.0), (0.0, 40.0)),
        ("behind it", (0.0, -40.0), (0.0, -10.0), (0.0, 40.0)),
    ] {
        let walk = |with: bool| {
            let mut w = bare(None);
            let id = stand(&mut w, 1, SquadRole::LineInfantry, from, 0.0);
            steps(&mut w, 16);
            let at = if with { (0.0, -26.0) } else { (60.0, 60.0) };
            let car = stand(&mut w, 1, SquadRole::LightTank, at, 0.0);
            if with {
                go(&mut w, car, car_to.0, car_to.1, None);
            }
            go(&mut w, id, to.0, to.1, None);
            let mut track = Vec::new();
            for _ in 0..96 {
                w.step();
                track.push(men(&w, id));
            }
            track
        };
        let (with, without) = (walk(true), walk(false));
        for (tick, (a, b)) in with.iter().zip(&without).enumerate() {
            for (p, q) in a.iter().zip(b) {
                assert!(gap(*p, *q) < 0.01, "{name}: {p:?} and {q:?} at tick {tick}");
            }
        }
    }
}

/// A heavy hull turns on the spot where a squad is to pass: they walk round its corners and
/// nobody stops for it for long.
#[test]
fn bug586_round_a_tank_that_turns() {
    for lane in [0.0, 1.5, -2.5] {
        let mut w = bare(None);
        let car = stand(&mut w, 1, SquadRole::TankDestroyer, (0.0, 0.0), 0.0);
        let id = stand(&mut w, 1, SquadRole::LineInfantry, (lane, -10.0), 0.0);
        steps(&mut w, 16);
        go(&mut w, car, 1.0, -60.0, None);
        go(&mut w, id, lane, 14.0, None);
        let seen = watch(&mut w, id, car, 100);
        assert_eq!(seen.clipped, 0, "at {lane}: too near the hull");
        assert!(seen.shoved < 0.01, "at {lane}: shoved {:.2} m", seen.shoved);
        let sq = &w.squads[&id];
        let off = gap((sq.x, sq.z), (lane, 14.0));
        assert!(off < 1.0, "at {lane}: {off:.1} m to go");
        for p in men(&w, id) {
            assert!(gap(p, (lane, 14.0)) < 5.0, "at {lane}: a man is at {p:?}");
        }
    }
}

/// A hull across the only gap there is that never gets done turning holds nobody up for good.
#[test]
fn bug586_patience_has_an_end() {
    let mut w = bare(None);
    let wall = |id, side: f32| piece(id, (side * 64.8, 0.0), 0.0, (63.0, 0.2));
    w.nav.set_foot_walls(vec![wall(1, -1.0), wall(2, 1.0)]);
    let car = stand(&mut w, 1, SquadRole::TankDestroyer, (0.0, 0.0), 0.0);
    let id = stand(&mut w, 1, SquadRole::LineInfantry, (0.0, -9.0), 0.0);
    steps(&mut w, 16);
    go(&mut w, id, 0.0, 12.0, None);
    for tick in 0..40 * SIM_TICK_HZ {
        let sq = w.squads.get_mut(&car).unwrap();
        (sq.x, sq.z, sq.hull_pivoting) = (0.0, 0.0, true);
        sq.facing_yaw = std::f32::consts::FRAC_PI_2 + [0.03, -0.03][tick as usize % 2];
        sq.target_pos = Some((-30.0, 0.0));
        sq.waypoints = vec![(-30.0, 0.0)];
        w.step();
        // Who is held up is not hung up: he does not climb over what will be gone in a moment.
        let sq = &w.squads[&id];
        for (wait, stuck) in sq.gait.waits.iter().zip(&sq.slot_stuck_secs) {
            assert!(
                *wait < 1.0 || *stuck < 0.5,
                "tick {tick}: {wait} s, hung for {stuck} s"
            );
        }
    }
    let there = men(&w, id).iter().filter(|p| p.1 > 6.0).count();
    assert_eq!(there, 4, "{:?}", men(&w, id));
}

/// BUG-617: a squad sent into a house while it hangs under its parachutes goes in when it is
/// down. The order was given up after three ticks without a step.
#[test]
fn bug617_a_house_ordered_in_the_air_is_entered() {
    let mut w = bare(None);
    put_house(&mut w, (24.0, 0.0), (4.0, 4.0));
    let house = w.world_buildings[0].id;
    let id = stand(&mut w, 0, SquadRole::LineInfantry, (0.0, 0.0), 0.0);
    let man = |model_index| crate::commanders::paradrops::ParachuteModel {
        model_index,
        start_altitude_m: 40.0,
        land_x: 0.0,
        land_z: 0.0,
        fall_secs: 6.0,
        doomed: false,
    };
    w.m57.drops.push(crate::commanders::paradrops::ParatrooperDrop {
        squad_id: id,
        team: 0,
        target_x: 0.0,
        target_z: 0.0,
        centre_x: 0.0,
        centre_z: 0.0,
        heading: 0.0,
        near_beacon: false,
        elapsed_secs: 0.0,
        models: (0..w.squads[&id].models as usize).map(man).collect(),
    });
    let enter = SimCommand::Garrison {
        squad_id: id,
        building_id: house,
    };
    w.apply_commands(0, &[enter]);
    while w.is_paradropping(id) {
        assert_eq!(w.pending_garrison.get(&id), Some(&house));
        assert_eq!((w.squads[&id].x, w.squads[&id].z), (0.0, 0.0));
        w.step();
    }
    steps(&mut w, 15 * SIM_TICK_HZ as usize);
    assert_eq!(w.squads[&id].garrisoned_in, Some(house));
}
