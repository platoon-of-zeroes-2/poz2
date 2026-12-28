//! Milestone 85 (BUG-497 to BUG-499, BUG-588): how a squad comes out of a door.
//!
//! **By the door.** The production step put a new squad within 4.5 m of the *middle* of its
//! building, and the next tick the building pushed it out through the nearest wall, wherever
//! that led: between two base structures from which nobody gets out, or a car into a gap
//! narrower than itself. It now comes out in front of the building, looking away from it, on
//! ground it can leave ([`SimWorld::m85_way_out`], [`SimWorld::m85_drive_out`]); its men walk
//! out in two files and form up.
//!
//! **By road.** Retail `spawner_ext/spawn_items/*/spawn_at_map_entry_point` says which units a
//! building does not hold: every vehicle but the Goliath, and every anti-tank gun and field
//! howitzer, enter the map at the player's entry point and drive or are manhandled to the
//! building. Only what a Motor Pool or Tank Depot built used to ([`comes_by_road`]).
//!
//! **Out of a house or a vehicle** a squad steps shoulder to shoulder, on the ground before the
//! door or behind the tail, and spreads out from there ([`SimWorld::m85_step_out`]).

use poz2_map::portable_math::PortableMath;
use crate::formation::rotate_local;
use crate::garrison::house_footprints::HouseBox;
use crate::vehicles::tank_hulls::{Hull, SOLDIER_HULL_CLEARANCE_M};
use crate::movement::infantry_gait::{off_the_map, SQUEEZE_M};
use crate::{
    BuildingId, BuildingKind, NavAgent, PlayerId, STRUCTURE_MODEL_CLEARANCE,
    STRUCTURE_VEHICLE_CLEARANCE, SimWorld, Squad, SquadId, SquadRole, building_obstacle_radius,
    dist_sq, segment_disc_hit, wrap_angle,
};

/// How far (m) before the wall of its building a new squad forms up, and how far to either
/// side of the door.
const DOOR_STEP_M: f32 = 2.4;
pub(crate) const DOOR_PLAY_M: f32 = 2.5;
/// The two files its men come out in: metres between the files, between two men of one, and
/// from the wall to the last man.
const DOOR_FILES_M: f32 = 1.1;
const DOOR_RANKS_M: f32 = 0.9;
const DOOR_SILL_M: f32 = 0.6;

/// Whether retail brings the squad in from the player's map entry point
/// (`spawner_ext/spawn_items/*/spawn_at_map_entry_point`) rather than out of the building
/// that trains it.
pub fn comes_by_road(role: SquadRole, retail_squad: &str) -> bool {
    match role {
        r if r.is_vehicle() => !retail_squad.contains("goliath"),
        SquadRole::AtGun => true,
        // The 75 mm pack howitzer and the leIG 18, which share the mortars' role.
        SquadRole::Mortar => {
            retail_squad.contains("pack_howitzer") || retail_squad.contains("le_ig_18")
        }
        _ => false,
    }
}

/// Room (m) round the centre of a hull that comes out of its building: half its length and a
/// little to turn on.
const DRIVE_OUT_ROOM_M: f32 = 4.0;

/// Spots round `(x, z)` out to 18 m, the nearest first.
fn way_out_spots((x, z): (f32, f32)) -> impl Iterator<Item = (f32, f32)> {
    (0..=24).flat_map(move |ring| {
        let turns = if ring == 0 { 1 } else { 16 };
        (0..turns).map(move |k| {
            let a = k as f32 * std::f32::consts::TAU / 16.0;
            let r = ring as f32 * 0.75;
            (x + a.psin() * r, z + a.pcos() * r)
        })
    })
}

impl SimWorld {
    /// BUG-497: where a squad on foot comes out that would appear at `(x, z)`: there, or on
    /// the nearest ground from which it gets anywhere, clear of every base structure.
    pub(crate) fn m85_way_out(&self, (x, z): (f32, f32)) -> (f32, f32) {
        let discs = self.structure_footprints();
        let good = |p: (f32, f32)| {
            discs
                .iter()
                .all(|d| (p.0 - d.0).phypot(p.1 - d.1) >= d.2 + SQUEEZE_M)
                && self.nav.leads_somewhere(p.0, p.1)
        };
        way_out_spots((x, z)).find(|&p| good(p)).unwrap_or((x, z))
    }

    /// BUG-498: where a hull driven by `agent` comes out of the building at `door` that would
    /// appear at `(x, z)`: there, or on the nearest ground in sight of the door with room to
    /// turn round on ([`DRIVE_OUT_ROOM_M`]); failing that, on the nearest clear of every
    /// building by its clearance. It drives off from either without coming nearer to one.
    ///
    /// The exit in front of a post lay 0.2 m inside that post's own clearance, whatever stood
    /// beside it. In a US Forces base the headquarters and a pillbox left 4.8 m there, a hull
    /// needs 5.2 m, and every car and tank that came out stood in the gap for good.
    pub(crate) fn m85_drive_out(
        &self,
        door: (f32, f32),
        (x, z): (f32, f32),
        agent: NavAgent,
    ) -> (f32, f32) {
        let discs = self.vehicle_footprints();
        let (hw, hh) = (self.playable_width * 0.49, self.playable_height * 0.49);
        let sees_door = |p: (f32, f32)| {
            discs.iter().all(|d| {
                (door.0 - d.0).phypot(door.1 - d.1) <= d.2 + 1.0
                    || segment_disc_hit(door.0, door.1, p.0, p.1, d.0, d.1, d.2 + 1.0).is_none()
            })
        };
        let least = STRUCTURE_VEHICLE_CLEARANCE + 0.05;
        for (room, in_sight) in [(DRIVE_OUT_ROOM_M, true), (least, true), (least, false)] {
            let mut shut = std::collections::BTreeSet::new();
            let spot = way_out_spots((x, z)).find(|&p| {
                p.0.abs() <= hw
                    && p.1.abs() <= hh
                    && discs
                        .iter()
                        .all(|d| (p.0 - d.0).phypot(p.1 - d.1) >= d.2 + room)
                    && (!in_sight || sees_door(p))
                    && self.nav.drives_off(p, agent, &mut shut)
            });
            if let Some(p) = spot {
                return p;
            }
        }
        (x, z)
    }

    /// The ground before the headquarters `hq` of `pid` where a squad moved by `agent` comes
    /// out.
    pub(crate) fn m85_before_hq(
        &self,
        pid: PlayerId,
        hq: (f32, f32),
        agent: NavAgent,
    ) -> (f32, f32) {
        let out = building_obstacle_radius(BuildingKind::Hq) + DOOR_STEP_M;
        let (dx, dz) = rotate_local((0.0, out), self.base_front(pid));
        let at = (hq.0 + dx, hq.1 + dz);
        if agent.is_infantry() {
            self.m85_way_out(at)
        } else {
            self.m85_drive_out(hq, at, agent)
        }
    }

    /// Before the door of building `bid`: where squad `sid` forms up when it has come out, and
    /// the way it then looks.
    fn m85_door_step(&self, sid: SquadId, bid: BuildingId) -> Option<((f32, f32), f32)> {
        let b = self.buildings.iter().find(|b| b.id == bid)?;
        let sq = self.squads.get(&sid)?;
        let (yaw, play) = self.m85_door(b);
        let side = aside(sid, play);
        let out = building_obstacle_radius(b.kind) + DOOR_STEP_M;
        let (dx, dz) = rotate_local((side, out), yaw);
        let at = (b.x + dx, b.z + dz);
        if sq.role.is_vehicle() {
            let at = self.m85_drive_out((b.x, b.z), at, sq.nav_agent());
            Some((at, (at.0 - b.x).patan2(at.1 - b.z)))
        } else {
            Some((self.m85_way_out(at), yaw))
        }
    }

    /// BUG-498, BUG-499: squad `sid`, which building `bid` has just trained, comes to its
    /// base: out of the door, or by road ([`comes_by_road`]). From there it goes to the
    /// building's rally point.
    pub(crate) fn m85_come_out(&mut self, sid: SquadId, bid: BuildingId) {
        let Some((at, facing)) = self.m85_door_step(sid, bid) else {
            return;
        };
        let Some(b) = self.buildings.iter().find(|b| b.id == bid) else {
            return;
        };
        let (door, sill) = ((b.x, b.z), building_obstacle_radius(b.kind));
        let (yaw, play) = self.m85_door(b);
        let side = aside(sid, play);
        let (owner, rally) = (b.owner, b.rally_point);
        let Some(sq) = self.squads.get_mut(&sid) else {
            return;
        };
        if comes_by_road(sq.role, &sq.retail_squad) {
            let (x, z) = rally.unwrap_or(at);
            if sq.role.is_vehicle() {
                self.route_offmap_vehicle_arrival(sid, owner, x, z);
            } else {
                self.route_offmap_infantry_arrival(sid, owner, x, z);
            }
            return;
        }
        let places = fall_in(sq, at, facing);
        if sq.role.is_infantry() {
            // Out of the door in two files, the first men foremost.
            let ranks = sq.slot_offsets.len().div_ceil(2);
            for (i, o) in sq.slot_offsets.iter_mut().enumerate() {
                let file = if i % 2 == 0 { -0.5 } else { 0.5 } * DOOR_FILES_M;
                let rank = (ranks - 1 - i / 2) as f32 * DOOR_RANKS_M;
                let (dx, dz) = rotate_local((side + file, sill + DOOR_SILL_M + rank), yaw);
                *o = (door.0 + dx - at.0, door.1 + dz - at.1);
            }
            sq.slot_goal_offsets = places;
        }
        if let Some((rx, rz)) = rally {
            let agent = sq.nav_agent();
            let path = self.nav.find_path_for(at.0, at.1, rx, rz, agent);
            if let Some(sq) = self.squads.get_mut(&sid) {
                sq.waypoints = path;
                sq.target_pos = sq.waypoints.first().copied();
            }
        }
    }

    /// The squad a match starts with stands before its headquarters and looks the way that
    /// does.
    pub(crate) fn m85_fall_in_before_hq(&mut self, sid: SquadId) {
        let Some(owner) = self.squads.get(&sid).map(|s| s.owner) else {
            return;
        };
        let hq = self
            .buildings
            .iter()
            .find(|b| b.owner == owner && b.kind == BuildingKind::Hq)
            .map(|b| b.id);
        if let Some((at, facing)) = hq.and_then(|hq| self.m85_door_step(sid, hq))
            && let Some(sq) = self.squads.get_mut(&sid)
        {
            fall_in(sq, at, facing);
        }
    }
}

/// Men who have just come out of a house or a vehicle stand this far (m) apart ...
const OUT_SPACING_M: f32 = 0.75;
/// ... and nobody farther (m) than this from the middle of his squad ...
const OUT_REACH_M: f32 = 4.0 * OUT_SPACING_M;
/// ... which stands this far (m) from the hull it climbed out of.
const OUT_OF_HULL_M: f32 = SOLDIER_HULL_CLEARANCE_M + 0.6;
/// A second squad climbs out this far (m) to the side of the first.
const OUT_ASIDE_M: f32 = 2.5;

impl SimWorld {
    /// Whether a man of a squad at `at` can stand at a spot up to `reach` metres off: on open
    /// ground no wall, house, structure or hull keeps him from.
    pub(crate) fn m85_ground_round(
        &self,
        at: (f32, f32),
        reach: f32,
        hull: Option<&Hull>,
    ) -> impl Fn((f32, f32)) -> bool + '_ {
        let discs = self.structure_footprints();
        let standing = self.world_buildings.iter().filter(|b| !b.destroyed);
        let houses: Vec<HouseBox> = standing
            .map(HouseBox::of)
            .filter(|h| h.near(at, reach))
            .collect();
        let mut hulls = self.m84_hulls_near(at.0, at.1, reach);
        hulls.extend(self.m85_parked_hulls_near(at.0, at.1, reach));
        hulls.extend(hull.cloned());
        move |p| {
            !off_the_map(self.playable_width, self.playable_height, p.0, p.1)
                && !crate::soldier_nav_blocked_for(&self.nav, &discs, p.0, p.1, NavAgent::Infantry)
                && !self.nav.foot_wall_crossed_pad(at, p, false, 0.05)
                && discs.iter().all(|&(x, z, r)| {
                    dist_sq(p.0, p.1, x, z) >= (r + STRUCTURE_MODEL_CLEARANCE).powi(2)
                })
                && !houses.iter().any(|h| h.holds(p) || h.hit_by(at, p))
                && !hulls
                    .iter()
                    .any(|h| h.clips(p.0, p.1, SOLDIER_HULL_CLEARANCE_M))
        }
    }

    /// BUG-588: squad `sid` steps out of a house or a vehicle whose middle is at `from`, and
    /// gathers at `at`.
    ///
    /// Its men used to come out as they had stood behind the windows, only about another
    /// middle: one beyond the fence beside the door, one in the fence, one in the house again,
    /// which put him out at its other end. A machine gunner stood in a wall for a minute and a
    /// half while his crew ran home.
    pub(crate) fn m85_step_out(
        &mut self,
        sid: SquadId,
        from: (f32, f32),
        at: (f32, f32),
        hull: Option<&Hull>,
    ) {
        // BUG-629 (M86): in the doorway of a house shoulder to shoulder.
        let apart = if hull.is_some() {
            OUT_SPACING_M
        } else {
            crate::garrison::house_doors::DOOR_SPACING_M
        };
        let spots: Vec<(f32, f32)> = {
            let stands = self.m85_ground_round(at, OUT_REACH_M, hull);
            let out = (at.0 - from.0).patan2(at.1 - from.1);
            // The first men straight on, the others to both sides of them.
            let ring = |n: i32| {
                let sixth = std::f32::consts::TAU / (6 * n) as f32;
                (0..6 * n).map(move |k| {
                    let side = if k % 2 == 0 { -(k / 2) } else { k / 2 + 1 };
                    let (s, c) = (out + side as f32 * sixth).psin_cos();
                    let r = n as f32 * apart;
                    (at.0 + s * r, at.1 + c * r)
                })
            };
            let round = ring(1).chain(ring(2)).filter(|&p| stands(p));
            std::iter::once(at).chain(round).collect()
        };
        let Some(sq) = self.squads.get_mut(&sid) else {
            return;
        };
        (sq.x, sq.z) = at;
        for (i, o) in sq.slot_offsets.iter_mut().enumerate() {
            let p = spots.get(i).copied().unwrap_or(at);
            *o = (p.0 - at.0, p.1 - at.1);
        }
        sq.slot_stuck_secs.clear();
        sq.gait.steps.clear();
        sq.gait.waits.clear();
    }

    /// BUG-588: the squads `out` climb out of vehicle `tid`: behind its tail, or where there
    /// is no room beside it, or before it. They used to be put three metres behind its middle,
    /// which is inside a half-track, and whatever stood there.
    pub(crate) fn m85_climb_out(&mut self, tid: SquadId, out: &[SquadId]) {
        let Some(t) = self.squads.get(&tid) else {
            return;
        };
        let (from, yaw, hull) = ((t.x, t.z), t.facing_yaw, self.m85_hull_of(t));
        let (across, along) = self.vehicle_hull_half(t);
        let (flank, end) = (across + OUT_OF_HULL_M, along + OUT_OF_HULL_M);
        for (k, &sid) in out.iter().enumerate() {
            let side = k as f32 * OUT_ASIDE_M;
            let spots = [
                (side, -end),
                (-side, -end),
                (flank, -side),
                (-flank, -side),
                (flank, side),
                (-flank, side),
                (side, end),
                (-side, end),
            ]
            .map(|o| {
                let (dx, dz) = rotate_local(o, yaw);
                (from.0 + dx, from.1 + dz)
            });
            let good = |&p: &(f32, f32)| {
                self.nav.leads_somewhere(p.0, p.1)
                    && !self.nav.foot_wall_crossed_pad(from, p, false, 0.05)
                    && self.m85_ground_round(p, OUT_REACH_M, Some(&hull))(p)
            };
            let at = spots.iter().copied().find(good);
            let at = at.unwrap_or_else(|| self.m85_way_out(spots[0]));
            self.m85_step_out(sid, from, at, Some(&hull));
        }
    }
}

/// How far (m) squad `sid` comes out to the side of a door that leaves it `play` metres, so
/// that two in a row do not stand on one spot.
fn aside(sid: SquadId, play: f32) -> f32 {
    (sid as f32 * 1.7).psin() * play
}

/// Stand `sq` at `at`, looking along `facing`, with its formation turned to match. Returns its
/// men's places.
pub(crate) fn fall_in(sq: &mut Squad, at: (f32, f32), facing: f32) -> Vec<(f32, f32)> {
    let turn = wrap_angle(facing - sq.facing_yaw);
    (sq.x, sq.z) = at;
    sq.facing_yaw = facing;
    sq.turret_yaw = facing;
    for o in &mut sq.slot_offsets {
        *o = rotate_local(*o, turn);
    }
    sq.slot_offsets.clone()
}
