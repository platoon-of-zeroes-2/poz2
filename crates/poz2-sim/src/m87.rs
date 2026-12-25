//! Milestone 87: soldiers beside wrecks, guns beside buildings, tanks over rubble.
//!
//! - BUG-640: men in cover at a tank wreck knelt inside its front plate. A wreck the map
//!   places got no hull at all unless the compiled grid blocks cells under it, which it
//!   does for one in three; and its cover line lay across the hull instead of along it, so
//!   the slots behind that line were inside the armour. Every wreck is now the turned box
//!   of its retail simbox, the map's own like a battle wreck.
//! - BUG-642: a team weapon does not set up while its gun reaches into a building. The crew
//!   wheels it to the nearest clear ground first ([`SimWorld::m87_wheel_guns_clear`]).
//! - BUG-643: medium and heavy tanks drive over the rubble of a collapsed house
//!   ([`crate::pathing::NavGrid::lay_house_rubble`]).

use std::f32::consts::{FRAC_PI_2, FRAC_PI_3, FRAC_PI_6};

use poz2_map::ScenarioMap;

use crate::m56::HouseBox;
use crate::m84::{Hull, SOLDIER_HULL_CLEARANCE_M};
use crate::pathing::{NavAgent, NavGrid};
use crate::{SIM_DT, SimWorld, Squad, SquadId, SquadRole, dist_sq};

// ---------------------------------------------------------------------------------------
// BUG-640: wreck hulls
// ---------------------------------------------------------------------------------------

/// Two men moved out of the same hull stay this far apart (m).
pub const MEN_APART_M: f32 = 0.7;
/// Farthest a man is moved out of a hull with nothing free beside it (m).
const FAR_PUSH_MAX_M: f32 = 16.0;

/// The cover of the map's vehicle props laid along their hulls.
///
/// A vehicle blueprint is long along its local z axis, the way it drives; walls and fences,
/// for which the cover lines are built, are long along x. Idempotent.
pub(crate) fn lay_vehicle_cover_along_hulls(map: &mut ScenarioMap) {
    let props = map.map_vehicle_props();
    if props.is_empty() {
        return;
    }
    let by_id: std::collections::BTreeMap<u32, _> =
        props.iter().map(|p| (p.entity_id, p)).collect();
    for o in &mut map.cover.objects {
        let Some(p) = by_id.get(&o.entity_id) else {
            continue;
        };
        let (s, c) = p.yaw.sin_cos();
        (o.tangent_x, o.tangent_z) = (s, c);
        (o.normal_x, o.normal_z) = (-c, s);
        (o.half_len, o.half_depth) = (p.half_len, p.half_width);
    }
}

/// The nearest open ground outside every hull, looked for all round and far out: what is
/// left for a man whose own side of the hull is shut.
pub(crate) fn out_of_hulls(
    nav: &NavGrid,
    hulls: &[Hull],
    (px, pz): (f32, f32),
) -> Option<(f32, f32)> {
    let clear = SOLDIER_HULL_CLEARANCE_M;
    (1..=(FAR_PUSH_MAX_M / 0.25) as i32)
        .flat_map(|k| (0..24).map(move |t| (k as f32 * 0.25, t as f32 * 0.2618)))
        .map(|(d, turn)| (px + d * turn.sin(), pz + d * turn.cos()))
        .find(|&(x, z)| {
            !hulls.iter().any(|h| h.clips(x, z, clear))
                && !nav.is_blocked_world_for(x, z, NavAgent::Infantry)
        })
}

/// Move the places of a squad's men out of `hulls`, no two onto the same spot. `true` when
/// one was moved.
pub(crate) fn spots_clear_of_hulls(
    nav: &NavGrid,
    hulls: &[Hull],
    spots: &mut [(f32, f32)],
) -> bool {
    let clips = |p: (f32, f32)| {
        hulls
            .iter()
            .any(|h| h.clips(p.0, p.1, SOLDIER_HULL_CLEARANCE_M))
    };
    let mut settled: Vec<bool> = spots.iter().map(|&p| !clips(p)).collect();
    let mut moved = false;
    for i in 0..spots.len() {
        if settled[i] {
            continue;
        }
        let stand = |p: (f32, f32)| {
            spots
                .iter()
                .zip(&settled)
                .all(|(q, s)| !s || dist_sq(p.0, p.1, q.0, q.1) >= MEN_APART_M * MEN_APART_M)
        };
        spots[i] = crate::m84::clear_of_where(nav, hulls, spots[i], stand);
        settled[i] = true;
        moved = true;
    }
    moved
}

impl SimWorld {
    /// The hulls of the wrecks and parked vehicles the map places within `reach` (m) of
    /// `(x, z)`, as they stand: turned, in their retail size.
    pub(crate) fn m87_map_wreck_boxes_near(&self, x: f32, z: f32, reach: f32) -> Vec<Hull> {
        self.m84_map_hull_props()
            .iter()
            .filter(|p| {
                let r = reach + p.half_len.hypot(p.half_width);
                dist_sq(x, z, p.x, p.z) <= r * r && !self.destroyed_props.contains(&p.entity_id)
            })
            .map(|p| Hull::Box {
                x: p.x,
                z: p.z,
                yaw: p.yaw,
                half_len: p.half_len,
                half_width: p.half_width,
            })
            .collect()
    }
}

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

/// What a gun may not reach into: intact houses and base structures.
#[derive(Debug, Clone, Default)]
pub(crate) struct GunWalls {
    pub houses: Vec<HouseBox>,
    /// `(x, z, radius)`.
    pub discs: Vec<(f32, f32, f32)>,
}

impl GunWalls {
    /// Whether a gun with footprint `f` at `at`, looking along `yaw`, reaches into one.
    pub(crate) fn clip(&self, f: GunFootprint, at: (f32, f32), yaw: f32) -> bool {
        let (s, c) = yaw.sin_cos();
        let mid = 0.5 * (f.front - f.back);
        let centre = (at.0 + s * mid, at.1 + c * mid);
        let (hl, hw) = (0.5 * (f.front + f.back), f.half_width);
        let near = hl.hypot(hw) + GUN_WALL_GAP_M;
        let corners = [(hl, hw), (hl, -hw), (-hl, -hw), (-hl, hw)]
            .map(|(a, b)| (centre.0 + s * a + c * b, centre.1 + c * a - s * b));
        self.houses
            .iter()
            .filter(|h| h.near(centre, near))
            .any(|h| boxes_overlap(&corners, &h.walls_out(GUN_WALL_GAP_M)))
            || self.discs.iter().any(|&(x, z, r)| {
                let (dx, dz) = (x - centre.0, z - centre.1);
                let (a, b) = (dx * s + dz * c, dx * c - dz * s);
                (a.abs() - hl).max(0.0).hypot((b.abs() - hw).max(0.0)) < r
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
    sq.role.is_team_weapon()
        && sq.models > 0
        && sq.speed > 0.05
        && sq.target_pos.is_none()
        && sq.waypoints.is_empty()
        && !sq.retreating
        && sq.garrisoned_in.is_none()
        && sq.boarded_in.is_none()
}

/// The weapon of `sq` cannot go down here yet: it would reach into a building, or does so
/// while it still turns to where it is to look.
pub(crate) fn gun_waits(sq: &Squad, walls: &GunWalls) -> bool {
    stands_to_set_up(sq)
        && gun_footprint(&sq.retail_squad, sq.role).is_some_and(|f| {
            [Some(sq.facing_yaw), sq.desired_facing]
                .into_iter()
                .flatten()
                .any(|yaw| walls.clip(f, (sq.x, sq.z), yaw))
        })
}

/// Whether the weapon of `sq`, set up where it stands, would reach into a building.
pub(crate) fn gun_clips(sq: &Squad, walls: &GunWalls) -> bool {
    stands_to_set_up(sq)
        && gun_footprint(&sq.retail_squad, sq.role).is_some_and(|f| {
            walls.clip(f, (sq.x, sq.z), sq.desired_facing.unwrap_or(sq.facing_yaw))
        })
}

/// The nearest ground to `at` where a gun looking along `yaw` clears every wall, reached
/// straight without crossing a house, a wall or shut ground.
fn clear_gun_spot(
    nav: &NavGrid,
    walls: &GunWalls,
    f: GunFootprint,
    at: (f32, f32),
    yaw: f32,
) -> Option<(f32, f32)> {
    let open = |p: (f32, f32)| !nav.is_blocked_world_for(p.0, p.1, NavAgent::Infantry);
    let reached = |p: (f32, f32)| {
        let n = (p.0 - at.0).hypot(p.1 - at.1).ceil().max(1.0) as i32;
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
    (1..=(SHOVE_MAX_M / 0.25) as i32)
        .flat_map(|k| (0..24).map(move |t| (k as f32 * 0.25, yaw + t as f32 * 0.2618)))
        .map(|(d, turn)| (at.0 + d * turn.sin(), at.1 + d * turn.cos()))
        .find(|&p| !walls.clip(f, p, yaw) && open(p) && reached(p))
}

impl SimWorld {
    /// The buildings a gun may not reach into.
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
        }
    }

    /// BUG-642: a crew told to set up where its gun would reach into a building shoves it to
    /// the nearest clear ground and sets it up there, still looking the way it was told. A
    /// gun already down lifts its trails first. Until it is clear it does not set up
    /// (`step_movement` asks [`gun_waits`]).
    pub(crate) fn m87_wheel_guns_clear(&mut self, walls: &GunWalls) {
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
            crate::m79::begin_team_weapon_pack_up(sq);
            if sq.packup_timer_secs > 0.0 || sq.is_pinned() {
                continue;
            }
            let Some(f) = gun_footprint(&sq.retail_squad, sq.role) else {
                continue;
            };
            let yaw = sq.desired_facing.unwrap_or(sq.facing_yaw);
            let at = (sq.x, sq.z);
            // Boxed in for the way it looks: it looks along the nearest way that fits.
            let turns = [
                0.0, FRAC_PI_6, -FRAC_PI_6, FRAC_PI_3, -FRAC_PI_3, FRAC_PI_2, -FRAC_PI_2,
            ];
            let Some((turn, to)) = turns
                .into_iter()
                .find_map(|t| Some((t, clear_gun_spot(&self.nav, walls, f, at, yaw + t)?)))
            else {
                continue;
            };
            if turn != 0.0 {
                sq.desired_facing = Some(crate::wrap_angle(yaw + turn));
            }
            let left = (to.0 - at.0).hypot(to.1 - at.1);
            let step = (sq.speed * SHOVE_PACE * SIM_DT).min(left);
            let k = step / left.max(1e-4);
            let by = ((to.0 - at.0) * k, (to.1 - at.1) * k);
            sq.x += by.0;
            sq.z += by.1;
            // The men walk after it; they are not carried.
            for o in &mut sq.slot_offsets {
                o.0 -= by.0;
                o.1 -= by.1;
            }
        }
    }

    /// BUG-642: whether an order to `(x, z)` finds the gun of `sq` there already: shoved
    /// aside, because that spot reaches into a building. The AI repeats such an order every
    /// second, and the crew would run to and fro between the two and never set up.
    pub(crate) fn m87_gun_waits_beside(
        &self,
        sq: &Squad,
        (x, z): (f32, f32),
        facing: Option<f32>,
    ) -> bool {
        let far = (sq.x - x).hypot(sq.z - z);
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
        walls.clip(f, at, yaw)
            && clear_gun_spot(&self.nav, &walls, f, at, yaw)
                .is_some_and(|p| far <= (p.0 - x).hypot(p.1 - z) + SHOVED_HOLD_SLACK_M)
    }
}
