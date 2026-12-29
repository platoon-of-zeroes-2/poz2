//! Team weapons set up clear of buildings.
//!
//! - BUG-642: a team weapon does not set up while its gun reaches into a building. The crew
//!   wheels it to the nearest clear ground first ([`SimWorld::m87_wheel_guns_clear`]).
//! - Issue #93: nor does it on the spot of another team weapon: of two sent to one point the
//!   later comes to stand beside the first ([`GunBox`]).
//! - A gun that is down, or going down, is not lifted again because of a wall: it was clear
//!   when it went down. Where nothing fits the way it is told to look, the crew remembers
//!   what it settled for ([`GunPost`]) and does not try again each time it is told.

use poz2_map::portable_math::PortableMath;
use std::collections::BTreeSet;
use std::f32::consts::{FRAC_PI_2, FRAC_PI_3, FRAC_PI_6};

use serde::{Deserialize, Serialize};
use crate::{SIM_DT, SIM_TICK_HZ, SimWorld, Squad, SquadId, SquadRole, wrap_angle};
use crate::garrison::house_footprints::HouseBox;
use crate::pathing::{NavAgent, NavGrid};

// ---------------------------------------------------------------------------------------
// BUG-642: guns stay out of buildings
// ---------------------------------------------------------------------------------------

/// The ground a team weapon takes up in its firing position, in its own frame (m).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GunFootprint {
    pub half_width: f32,
    /// From its middle to the muzzle (or the gun shield), along its facing.
    pub front: f32,
    /// ... and back to the trail ends.
    pub back: f32,
}

const fn gun(half_width: f32, front: f32, back: f32) -> GunFootprint {
    GunFootprint {
        half_width,
        front,
        back,
    }
}

/// Footprints by a part of the squad blueprint's name, first match wins. Towed guns are the
/// bounds of their models, muzzle and trails included; tripods and mortars their retail
/// `entity_blueprint_ext/simbox`.
const GUN_FOOTPRINTS: &[(&str, GunFootprint)] = &[
    ("m1_57mm", gun(1.32, 2.95, 3.26)),
    ("6_pounder", gun(1.32, 2.95, 3.26)),
    ("pak40", gun(1.09, 3.28, 3.18)),
    ("pak43", gun(1.95, 5.64, 4.48)),
    ("53-k_45mm", gun(0.92, 2.35, 2.17)),
    ("zis", gun(0.98, 3.48, 3.48)),
    ("raketenwerfer", gun(0.71, 2.04, 2.30)),
    ("75mm_pack_howitzer", gun(0.78, 1.52, 2.94)),
    ("le_ig_18", gun(0.81, 1.05, 2.28)),
    ("land_mattress", gun(1.07, 2.23, 1.19)),
    ("25_pounder", gun(1.02, 2.00, 2.84)),
    ("mg42", gun(0.39, 1.54, 0.0)),
    ("mg34", gun(0.39, 1.92, 0.0)),
    ("british_machine_gun", gun(0.48, 1.77, 0.0)),
    ("m2hb", gun(0.54, 1.97, 0.03)),
    ("dshk", gun(0.28, 1.86, 0.14)),
    ("maxim", gun(0.25, 1.19, 0.0)),
    ("m1919", gun(0.25, 1.19, 0.0)),
    ("hm-120", gun(0.71, 1.41, 0.83)),
    ("grw34", gun(0.25, 0.89, 0.53)),
    ("82_41_mortar", gun(0.30, 0.40, 0.60)),
    ("mortar", gun(0.47, 0.99, 0.63)),
];

/// The footprint of the weapon of squad blueprint `stem`; a middling gun of its `role` when
/// the table does not know it. `None` for anything that is no team weapon.
pub fn gun_footprint(stem: &str, role: SquadRole) -> Option<GunFootprint> {
    let fallback = match role {
        SquadRole::AtGun => gun(1.1, 3.2, 3.2),
        SquadRole::MachineGun => gun(0.4, 1.6, 0.0),
        SquadRole::Mortar => gun(0.47, 0.99, 0.63),
        _ => return None,
    };
    let stem = stem.to_ascii_lowercase();
    let row = GUN_FOOTPRINTS.iter().find(|(key, _)| stem.contains(key));
    Some(row.map_or(fallback, |r| r.1))
}

/// How fast a crew shoves its gun clear of a wall (share of its walking pace).
const SHOVE_PACE: f32 = 0.6;
/// Farthest it is shoved (m).
const SHOVE_MAX_M: f32 = 14.0;
/// Air left between gun and wall (m).
const GUN_WALL_GAP_M: f32 = 0.15;
/// A gun this much farther (m) from its ordered spot than the nearest clear ground is there.
const SHOVED_HOLD_SLACK_M: f32 = 1.5;

/// A crew that has shoved its gun about for this long (ticks) sets it up where it stands.
const SHOVE_TICKS: u16 = 12 * SIM_TICK_HZ as u16;
/// The gun has left its post this far (m) from it, and an order to within this of where it
/// was told to stand is the same one again.
const POST_M: f32 = 1.5;
/// Two directions within this (rad) are the same one.
const SAME_WAY_RAD: f32 = crate::movement::infantry_gait::CREW_HOLDS_RAD;

/// Where a gun among walls was told to stand and look, and what its crew settled for.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GunPost {
    /// Where it was sent, and which way it was told to look there (rad).
    pub told: (f32, f32),
    pub asked: f32,
    /// Where it stands and looks instead.
    pub at: (f32, f32),
    pub laid: f32,
    /// How long the crew has been shoving it about.
    pub shoved_ticks: u16,
    /// No ground near it is clear: it goes down where it stands, wall or no wall.
    pub boxed_in: bool,
}

/// The last times a crew took its gun up of its own accord, and what it settled for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct GunCrewMemory {
    #[serde(default)]
    pub post: Option<GunPost>,
    /// When it last took the gun up to turn it where it stands, ...
    #[serde(default)]
    pub turned_tick: Option<u64>,
    /// ... and the squad it did so for, if it was for one to shoot.
    #[serde(default)]
    pub turned_for: Option<SquadId>,
    /// The squad it was last told to shoot, and since when.
    #[serde(default)]
    pub told: Option<(SquadId, u64)>,
    /// How often it was sent round to yet another squad before it had its gun down.
    #[serde(default)]
    pub changes: u8,
    /// Since when that squad is out of its range.
    #[serde(default)]
    pub out_of_range_tick: Option<u64>,
    /// The order to shoot that squad came as a change of plan, not as one of two given by
    /// turns: the crew turns to it at once.
    #[serde(default)]
    pub told_plainly: bool,
    /// How long (ticks) nobody has laid this vehicle's turret.
    #[serde(default)]
    pub turret_idle_ticks: u16,
}

/// The middles of two team weapons stay this far apart (m): as far as squads on foot are
/// kept, so that the crews have room as well as the guns.
const GUN_APART_M: f32 = 2.0 * crate::FOOT_SEPARATION_RADIUS_M;

/// The ground a team weapon holds that stands where it is to set up.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GunBox {
    id: SquadId,
    /// Down, or on its way down: it is not moved again.
    down: bool,
    f: GunFootprint,
    at: (f32, f32),
    yaw: f32,
}

impl GunBox {
    fn of(sq: &Squad) -> Option<Self> {
        if !holds_its_ground(sq) {
            return None;
        }
        Some(Self {
            id: sq.id,
            down: sq.setup_progress > 0.0,
            f: gun_footprint(&sq.retail_squad, sq.role)?,
            at: (sq.x, sq.z),
            yaw: sq.desired_facing.unwrap_or(sq.facing_yaw),
        })
    }
}

/// What a gun may not reach into: intact houses, base structures and other guns.
#[derive(Debug, Clone, Default)]
pub(crate) struct GunWalls {
    pub houses: Vec<HouseBox>,
    /// `(x, z, radius)`.
    pub discs: Vec<(f32, f32, f32)>,
    /// By squad id.
    guns: Vec<GunBox>,
    /// Machine gun teams in a walk-in trench: the trench says where they stand, and no gun
    /// beside it can make them move.
    dug_in: BTreeSet<SquadId>,
}

/// Corners in order of the footprint `f` of a gun at `at` looking along `yaw`, `air` metres
/// wider all round.
fn corners(f: GunFootprint, at: (f32, f32), yaw: f32, air: f32) -> [(f32, f32); 4] {
    let (s, c) = yaw.psin_cos();
    let mid = 0.5 * (f.front - f.back);
    let centre = (at.0 + s * mid, at.1 + c * mid);
    let (hl, hw) = (0.5 * (f.front + f.back) + air, f.half_width + air);
    [(hl, hw), (hl, -hw), (-hl, -hw), (-hl, hw)]
        .map(|(a, b)| (centre.0 + s * a + c * b, centre.1 + c * a - s * b))
}

impl GunWalls {
    /// `sq` has moved, gone down or left within the tick: the guns after it see that.
    pub(crate) fn note(&mut self, sq: &Squad) {
        let at = self.guns.binary_search_by_key(&sq.id, |g| g.id);
        match (at, GunBox::of(sq)) {
            (Ok(i), Some(g)) => self.guns[i] = g,
            (Ok(i), None) => {
                self.guns.remove(i);
            }
            (Err(i), Some(g)) => self.guns.insert(i, g),
            (Err(_), None) => {}
        }
    }

    /// Whether the gun of squad `id` would stand on the ground of another one: of one that
    /// is down, or else of the squad with the lower id, which goes first.
    fn clip_gun(&self, id: SquadId, f: GunFootprint, at: (f32, f32), yaw: f32) -> bool {
        if self.dug_in.contains(&id) {
            return false;
        }
        self.guns
            .iter()
            .filter(|g| g.id != id && (g.down || g.id < id))
            .filter(|g| (g.at.0 - at.0).abs().max((g.at.1 - at.1).abs()) < 2.0 * SHOVE_MAX_M)
            .any(|g| {
                (g.at.0 - at.0).phypot(g.at.1 - at.1) < GUN_APART_M
                    || boxes_overlap(
                        &corners(f, at, yaw, 0.0),
                        &corners(g.f, g.at, g.yaw, GUN_WALL_GAP_M),
                    )
            })
    }

    /// Whether squad `id` cannot set its gun up at `at` for a building or another gun.
    fn shut_for(&self, id: SquadId, f: GunFootprint, at: (f32, f32), yaw: f32) -> bool {
        self.clip(f, at, yaw) || self.clip_gun(id, f, at, yaw)
    }

    /// Whether a gun with footprint `f` at `at`, looking along `yaw`, reaches into one.
    pub(crate) fn clip(&self, f: GunFootprint, at: (f32, f32), yaw: f32) -> bool {
        let (s, c) = yaw.psin_cos();
        let mid = 0.5 * (f.front - f.back);
        let centre = (at.0 + s * mid, at.1 + c * mid);
        let (hl, hw) = (0.5 * (f.front + f.back), f.half_width);
        let near = hl.phypot(hw) + GUN_WALL_GAP_M;
        let corners = corners(f, at, yaw, 0.0);
        self.houses
            .iter()
            .filter(|h| h.near(centre, near))
            .any(|h| boxes_overlap(&corners, &h.walls_out(GUN_WALL_GAP_M)))
            || self.discs.iter().any(|&(x, z, r)| {
                let (dx, dz) = (x - centre.0, z - centre.1);
                let (a, b) = (dx * s + dz * c, dx * c - dz * s);
                (a.abs() - hl).max(0.0).phypot((b.abs() - hw).max(0.0)) < r
            })
    }
}

/// Separating axes of two rectangles given by their corners in order.
fn boxes_overlap(a: &[(f32, f32); 4], b: &[(f32, f32); 4]) -> bool {
    let apart = |p: &[(f32, f32); 4], q: &[(f32, f32); 4]| {
        (0..2).any(|i| {
            let axis = (p[i + 1].0 - p[i].0, p[i + 1].1 - p[i].1);
            let span = |r: &[(f32, f32); 4]| {
                r.iter()
                    .map(|c| c.0 * axis.0 + c.1 * axis.1)
                    .fold((f32::INFINITY, f32::NEG_INFINITY), |m, v| {
                        (m.0.min(v), m.1.max(v))
                    })
            };
            let ((p0, p1), (q0, q1)) = (span(p), span(q));
            p1 <= q0 || q1 <= p0
        })
    };
    !apart(a, b) && !apart(b, a)
}

/// A team weapon on foot that stands where it is to set up and can be shoved about.
fn stands_to_set_up(sq: &Squad) -> bool {
    holds_its_ground(sq) && sq.speed > 0.05
}

/// A team weapon on foot that stands where it is to set up.
fn holds_its_ground(sq: &Squad) -> bool {
    sq.role.is_team_weapon()
        && sq.models > 0
        && sq.target_pos.is_none()
        && sq.waypoints.is_empty()
        && !sq.retreating
        && sq.garrisoned_in.is_none()
        && sq.boarded_in.is_none()
}

/// The weapon of `sq` cannot go down here yet: it would reach into a building or stand on
/// another gun's ground, or does so
/// while it still turns to where it is to look.
pub(crate) fn gun_waits(sq: &Squad, walls: &GunWalls) -> bool {
    stands_to_set_up(sq)
        && !sq.gun_crew.post.is_some_and(|p| p.boxed_in)
        && gun_footprint(&sq.retail_squad, sq.role).is_some_and(|f| {
            [Some(sq.facing_yaw), sq.desired_facing]
                .into_iter()
                .flatten()
                .any(|yaw| walls.shut_for(sq.id, f, (sq.x, sq.z), yaw))
        })
}

/// Whether the weapon of `sq`, not yet down, would reach into a building or another gun
/// where it stands.
fn gun_clips(sq: &Squad, walls: &GunWalls) -> bool {
    stands_to_set_up(sq)
        && sq.setup_progress <= 0.0
        && !sq.gun_crew.post.is_some_and(|p| p.boxed_in)
        && gun_footprint(&sq.retail_squad, sq.role).is_some_and(|f| {
            walls.shut_for(sq.id, f, (sq.x, sq.z), sq.desired_facing.unwrap_or(sq.facing_yaw))
        })
}

/// The order in which the 24 directions round a gun (15 degrees each, 0 straight ahead) are
/// tried when another gun has its ground: to its sides first, last before and behind it.
const ASIDE: [u8; 24] = [
    6, 18, 5, 7, 17, 19, 4, 8, 16, 20, 3, 9, 15, 21, 2, 10, 14, 22, 1, 11, 13, 23, 0, 12,
];

/// The nearest ground to `at` where the gun of squad `id` looking along `yaw` clears every
/// wall and gun, reached straight without crossing a house, a wall or shut ground.
fn clear_gun_spot(
    nav: &NavGrid,
    walls: &GunWalls,
    id: SquadId,
    f: GunFootprint,
    at: (f32, f32),
    yaw: f32,
) -> Option<(f32, f32)> {
    let open = |p: (f32, f32)| !nav.is_blocked_world_for(p.0, p.1, NavAgent::Infantry);
    let reached = |p: (f32, f32)| {
        let n = (p.0 - at.0).phypot(p.1 - at.1).ceil().max(1.0) as i32;
        let on = |i: i32| {
            let t = i as f32 / n as f32;
            (at.0 + (p.0 - at.0) * t, at.1 + (p.1 - at.1) * t)
        };
        // Where it stands may be shut ground itself: it is on its way out of there.
        let mut out = false;
        (1..=n).all(|i| {
            let free = open(on(i));
            let stays = free || !out;
            out |= free;
            stays && !nav.foot_step_crosses_for(on(i - 1), on(i), false)
        }) && !walls.houses.iter().any(|h| !h.holds(at) && h.hit_by(at, p))
    };
    let by_a_wall = walls.clip(f, at, yaw);
    let turn = |t: usize| if by_a_wall { t as f32 } else { f32::from(ASIDE[t]) };
    (1..=(SHOVE_MAX_M / 0.25) as i32)
        .flat_map(|k| (0..24).map(move |t| (k as f32 * 0.25, yaw + turn(t) * 0.2618)))
        .map(|(d, turn)| (at.0 + d * turn.psin(), at.1 + d * turn.pcos()))
        .find(|&p| !walls.shut_for(id, f, p, yaw) && open(p) && reached(p))
}

/// The ways a boxed-in gun may look instead, beside the one it was told: the nearest first.
const TURNS: [f32; 7] = [
    0.0, FRAC_PI_6, -FRAC_PI_6, FRAC_PI_3, -FRAC_PI_3, FRAC_PI_2, -FRAC_PI_2,
];

/// A gun told again to look where nothing fits keeps looking the way it settled for, and one
/// that has left its post forgets it.
fn keep_post(sq: &mut Squad) {
    let Some(post) = sq.gun_crew.post else {
        return;
    };
    let off = (sq.x - post.at.0).phypot(sq.z - post.at.1);
    let same = |yaw: f32, way: f32| wrap_angle(yaw - way).abs() <= SAME_WAY_RAD;
    if !stands_to_set_up(sq)
        || off > POST_M
        || sq.desired_facing.is_some_and(|f| !same(f, post.asked) && !same(f, post.laid))
    {
        sq.gun_crew.post = None;
    } else if sq.desired_facing.is_some_and(|f| !same(f, post.laid)) {
        // Down already, or on its way round to there.
        sq.desired_facing = (!same(sq.facing_yaw, post.laid)).then_some(post.laid);
    }
}

impl SimWorld {
    /// The buildings and guns a gun may not reach into.
    pub(crate) fn m87_gun_walls(&self) -> GunWalls {
        let houses = self.world_buildings.iter().filter(|b| !b.destroyed);
        GunWalls {
            houses: houses
                .filter(|b| b.radius > 0.0)
                .map(HouseBox::of)
                .collect(),
            discs: self
                .buildings
                .iter()
                .map(|b| (b.x, b.z, crate::building_obstacle_radius(b.kind)))
                .chain(self.buildings.iter().flat_map(|b| self.m85_post_wings(b)))
                .chain(self.m85_standing_posts())
                .collect(),
            guns: self.squads.values().filter_map(GunBox::of).collect(),
            dug_in: self.m77_trench_seated(),
        }
    }

    /// BUG-642: a crew told to set up where its gun would reach into a building shoves it to
    /// the nearest clear ground and sets it up there, still looking the way it was told. Until
    /// it is clear it does not set up (`step_movement` asks [`gun_waits`]).
    ///
    /// A gun that is down stays down. It used to be taken up for every wall its barrel came
    /// to touch: when a friend nudged it, when a mortar swung round to its next target, or
    /// because it was told once more to look where there was no room. It went down again
    /// beside the wall and up again, for as long as the cause lasted.
    pub(crate) fn m87_wheel_guns_clear(&mut self, walls: &mut GunWalls) {
        self.squads.values_mut().for_each(keep_post);
        let ids: Vec<SquadId> = self
            .squads
            .values()
            .filter(|s| gun_clips(s, walls) && !self.pending_garrison.contains_key(&s.id))
            .map(|s| s.id)
            .collect();
        for id in ids {
            let Some(sq) = self.squads.get_mut(&id) else {
                continue;
            };
            if sq.packup_timer_secs > 0.0 || sq.is_pinned() {
                continue;
            }
            let Some(f) = gun_footprint(&sq.retail_squad, sq.role) else {
                continue;
            };
            let yaw = sq.desired_facing.unwrap_or(sq.facing_yaw);
            let at = (sq.x, sq.z);
            let post = sq.gun_crew.post.get_or_insert(GunPost {
                told: at,
                asked: yaw,
                at,
                laid: yaw,
                shoved_ticks: 0,
                boxed_in: false,
            });
            post.shoved_ticks += 1;
            // Boxed in for the way it looks: it looks along the nearest way that fits.
            let spot = TURNS
                .into_iter()
                .find_map(|t| Some((t, clear_gun_spot(&self.nav, walls, id, f, at, yaw + t)?)))
                .filter(|_| post.shoved_ticks <= SHOVE_TICKS);
            let Some((turn, to)) = spot else {
                // Nor any other way, or it gets nowhere: here, then.
                post.boxed_in = true;
                continue;
            };
            if turn != 0.0 {
                post.laid = wrap_angle(yaw + turn);
                sq.desired_facing = Some(post.laid);
            }
            let left = (to.0 - at.0).phypot(to.1 - at.1);
            let step = (sq.speed * SHOVE_PACE * SIM_DT).min(left);
            let k = step / left.max(1e-4);
            let by = ((to.0 - at.0) * k, (to.1 - at.1) * k);
            sq.x += by.0;
            sq.z += by.1;
            post.at = (sq.x, sq.z);
            // The men walk after it; they are not carried.
            for o in &mut sq.slot_offsets {
                o.0 -= by.0;
                o.1 -= by.1;
            }
            walls.note(sq);
        }
    }

    /// BUG-642: whether an order to `(x, z)` finds the gun of `sq` there already: shoved
    /// aside, because that spot reaches into a building or another gun has it. The AI repeats such an order every
    /// second, and the crew would run to and fro between the two and never set up.
    pub(crate) fn m87_gun_waits_beside(
        &self,
        sq: &Squad,
        (x, z): (f32, f32),
        facing: Option<f32>,
    ) -> bool {
        let far = (sq.x - x).phypot(sq.z - z);
        if !stands_to_set_up(sq) || far > SHOVE_MAX_M {
            return false;
        }
        let Some(f) = gun_footprint(&sq.retail_squad, sq.role) else {
            return false;
        };
        let walls = self.m87_gun_walls();
        let yaw = facing.or(sq.desired_facing).unwrap_or(sq.facing_yaw);
        // An order into the house itself ends at its wall.
        let mut at = (x, z);
        for h in &walls.houses {
            at = h.outside(at);
        }
        // Sent back to where there was no room for it.
        if sq.gun_crew.post.is_some_and(|p| {
            (p.told.0 - at.0).phypot(p.told.1 - at.1) <= POST_M
                && facing.is_none_or(|f| wrap_angle(f - p.asked).abs() <= SAME_WAY_RAD)
                // The gun it made way for may have left.
                && walls.shut_for(sq.id, f, p.told, p.asked)
        }) {
            return true;
        }
        walls.shut_for(sq.id, f, at, yaw)
            && clear_gun_spot(&self.nav, &walls, sq.id, f, at, yaw)
                .is_some_and(|p| far <= (p.0 - x).phypot(p.1 - z) + SHOVED_HOLD_SLACK_M)
    }
}
