//! #144: which low structure the pointer is on.
//!
//! A bunker, a gun pit or a wall is wide and low, and the camera looks at it from the side:
//! what the player points at is the wall facing him, while the ground under the pointer lies
//! metres behind it. These are picked by the box round the model as it is drawn, turned,
//! scaled and leaning with it, and not by the distance of that ground from their middle.

use bevy::prelude::*;
use poz2_sim::{BuildingKind, FieldDefense, FieldDefenseKind, PlacedBuilding, PlayerId, SimWorld, StructureId};

use crate::ice_surface::SurfaceHeight;
use crate::input::{self, EnemyInspectTarget, PlayerControlState};
use crate::scouted::Known;
use crate::units::UnitRenderLibrary;

/// Metres beside the model within which it is still picked when nothing is hit squarely, and the
/// share of the distance that takes its place from afar, where a metre is only a few pixels.
const MARGIN_M: f32 = 0.5;
const MARGIN_OF_DISTANCE: f32 = 0.01;

/// Structures whose middle the pointer passes farther off than this (m) are not measured.
const LOOK_WITHIN_M: f32 = 12.0;

/// Metres between two looks for a house along the ray.
const HOUSE_STEP_M: f32 = 0.5;

/// How far under its own foot a model still counts: what is dug in deeper cannot be seen.
const UNDER_FOOT_M: f32 = 0.2;

/// Height (m) of what has no model loaded.
const PLAIN_HEIGHT_M: f32 = 1.6;

/// The box round a model, in the frame it is drawn in.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Hull {
    seat: Transform,
    lo: Vec3,
    hi: Vec3,
}

impl Hull {
    fn new(seat: Transform, (lo, hi): (Vec3, Vec3)) -> Self {
        let foot = lo.y.max(-UNDER_FOOT_M / seat.scale.y.max(0.01));
        Self { seat, lo: lo.with_y(foot), hi: hi.with_y(hi.y.max(foot + 0.1)) }
    }

    pub fn middle(&self) -> Vec3 {
        self.seat.transform_point((self.lo + self.hi) * 0.5)
    }

    pub fn corners(&self) -> [Vec3; 8] {
        std::array::from_fn(|i| {
            let side = |bit: usize, lo: f32, hi: f32| if i & bit == 0 { lo } else { hi };
            let (lo, hi) = (self.lo, self.hi);
            self.seat.transform_point(Vec3::new(side(1, lo.x, hi.x), side(2, lo.y, hi.y), side(4, lo.z, hi.z)))
        })
    }

    /// How far along the ray it enters the box, made `grow` metres larger on every side.
    pub fn ray_t(&self, origin: Vec3, dir: Vec3, grow: f32) -> Option<f32> {
        let to_box = self.seat.compute_affine().inverse();
        let (o, d) = (to_box.transform_point3(origin), to_box.transform_vector3(dir));
        let grow = Vec3::splat(grow) / self.seat.scale.max(Vec3::splat(0.01));
        let (lo, hi) = (self.lo - grow, self.hi + grow);
        let (mut enter, mut leave) = (0.0f32, f32::INFINITY);
        for axis in 0..3 {
            if d[axis].abs() < 1.0e-6 {
                if o[axis] < lo[axis] || o[axis] > hi[axis] {
                    return None;
                }
                continue;
            }
            let (a, b) = ((lo[axis] - o[axis]) / d[axis], (hi[axis] - o[axis]) / d[axis]);
            enter = enter.max(a.min(b));
            leave = leave.min(a.max(b));
        }
        (enter <= leave).then_some(enter)
    }
}

/// The hull of a base bunker, which is a whole gun nest for some armies.
fn bunker_hull(world: &SimWorld, lib: Option<&UnitRenderLibrary>, b: &PlacedBuilding) -> Hull {
    let pose = crate::building_draw_pose(world, b);
    let model = lib.zip(world.players.get(b.owner as usize)).and_then(|(lib, p)| {
        let art = crate::building_art_kind(b, p.faction, lib);
        Some((crate::structure_seat(world, lib, art, pose), *lib.bounds.get(&art)?))
    });
    let (seat, bounds) = model.unwrap_or_else(|| {
        let half = poz2_sim::building_obstacle_radius(b.kind) + 0.6;
        let (x, z, yaw) = pose;
        let seat = Transform::from_xyz(x, world.surface_at(x, z), z).with_rotation(Quat::from_rotation_y(yaw));
        (seat, (Vec3::new(-half, 0.0, -half), Vec3::new(half, input::BUNKER_BODY_HEIGHT_M, half)))
    });
    Hull::new(seat, bounds)
}

/// The hull of a field defence with the pit its gun stands in.
fn defense_hull(known: Known, lib: Option<&UnitRenderLibrary>, d: &FieldDefense) -> Hull {
    let world = known.world;
    let model = lib.and_then(|lib| {
        let art = crate::field_defense_art(d, known, lib);
        let own = lib.bounds.get(&art).copied()?;
        let fill = crate::defense_piece_fill(world, known.defenses().into_iter(), d, art);
        let fit = crate::defense_visual_fit_len(d.kind, art, Some(own), d.yaw, fill);
        let seat = crate::defense_seat(world, lib, d.kind, art, (d.x, d.z), &fit);
        let (lo, hi) = (own.0 + fit.offset, own.1 + fit.offset);
        let pit = crate::units::emplacement_pit_art(d.kind).and_then(|pit| lib.bounds.get(&pit));
        Some((seat, pit.map_or((lo, hi), |pit| (lo.min(pit.0), hi.max(pit.1)))))
    });
    let (seat, bounds) = model.unwrap_or_else(|| {
        let along = input::defense_segment_half_len(d);
        let deep = along.map_or_else(|| crate::defense_clearance_radius(d.kind), |_| input::DEFENSE_SEGMENT_PICK_M * 0.5);
        let half = Vec2::new(along.unwrap_or(deep), deep);
        let rotation = match along {
            Some(_) => crate::defense_line_rotation(d.yaw, true),
            None => Quat::from_rotation_y(d.yaw),
        };
        let seat = Transform::from_xyz(d.x, world.surface_at(d.x, d.z), d.z).with_rotation(rotation);
        (seat, (Vec3::new(-half.x, 0.0, -half.y), Vec3::new(half.x, PLAIN_HEIGHT_M, half.y)))
    });
    Hull::new(seat, bounds)
}

/// A low structure under the pointer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LowHit {
    pub(crate) id: StructureId,
    /// Where it stands, `(x, z)`.
    pub(crate) x: f32,
    pub(crate) z: f32,
}

/// The base bunker or field defence, of either side, that the ray of the pointer meets: the first
/// one it hits, else the one it passes closest beside. None through the walls of a building or a
/// house that stands before it, and none beside the ray when that meets a building: a click on a
/// headquarters is not one on the sandbags at its foot. Mines are found on the ground, not here.
pub(crate) fn under_ray(known: Known, lib: Option<&UnitRenderLibrary>, (origin, dir): (Vec3, Vec3)) -> Option<LowHit> {
    let world = known.world;
    let dir = dir.normalize_or_zero();
    let near = |x: f32, z: f32| {
        let to = Vec3::new(x, world.surface_at(x, z), z) - origin;
        to.dot(dir) > 0.0 && to.reject_from_normalized(dir).length() < LOOK_WITHIN_M
    };
    let buildings = known.buildings();
    let bunkers = buildings
        .iter()
        .filter(|b| b.kind == BuildingKind::BaseBunker && b.hp > 0.0 && near(b.x, b.z))
        .map(|b| (LowHit { id: StructureId::Building(b.id), x: b.x, z: b.z }, bunker_hull(world, lib, b)));
    let defenses = known.defenses();
    let defenses = defenses
        .iter()
        .filter(|d| !d.kind.is_mine() && !d.destroyed && near(d.x, d.z))
        .map(|d| (LowHit { id: StructureId::Defense(d.id), x: d.x, z: d.z }, defense_hull(known, lib, d)));
    let hulls: Vec<(LowHit, Hull)> = bunkers.chain(defenses).collect();

    let square = hulls.iter().filter_map(|(hit, hull)| Some((*hit, hull.ray_t(origin, dir, 0.0)?)));
    let beside = || {
        let off = |hull: &Hull| (hull.middle() - origin).reject_from_normalized(dir).length();
        hulls
            .iter()
            .filter_map(|(hit, hull)| {
                let grow = MARGIN_M.max(origin.distance(hull.middle()) * MARGIN_OF_DISTANCE);
                Some((*hit, hull.ray_t(origin, dir, grow)?, off(hull)))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(hit, t, _)| (hit, t, f32::INFINITY))
    };
    // `behind`: how far off a building has to stand to leave it in sight.
    let square = square.min_by(|a, b| a.1.total_cmp(&b.1)).map(|(hit, t)| (hit, t, t));
    let (hit, t, behind) = square.or_else(beside)?;
    let hidden = buildings
        .iter()
        .filter(|b| b.kind != BuildingKind::BaseBunker && b.hp > 0.0)
        .any(|b| input::building_body_t(world, b, origin, dir).is_some_and(|wall| wall < behind));
    (!hidden && !behind_a_house(world, (origin, dir), t)).then_some(hit)
}

/// Whether the ray passes through a house of the map in its first `t` metres.
fn behind_a_house(world: &SimWorld, (origin, dir): (Vec3, Vec3), t: f32) -> bool {
    // Only where it is as low as the walls are high.
    let foot = origin + dir * t;
    let high = world.surface_at(foot.x, foot.z) + input::HOUSE_WALL_M;
    let from = if dir.y < -1.0e-3 { ((high - origin.y) / dir.y).clamp(0.0, t) } else { 0.0 };
    let steps = ((t - from) / HOUSE_STEP_M).ceil() as usize;
    let mut on_the_way = (0..steps).map(|i| origin + dir * (from + i as f32 * HOUSE_STEP_M));
    let houses: Vec<_> = world
        .world_buildings
        .iter()
        .filter(|h| !h.destroyed && (h.x - foot.x).hypot(h.z - foot.z) < t - from + LOOK_WITHIN_M * 2.0)
        .collect();
    !houses.is_empty() && on_the_way.any(|p| houses.iter().any(|h| h.footprint_contains(p.x, p.z, 0.0)))
}

/// What a click that hits none of the player's own squads opens the card of, with `low` under the
/// pointer: a squad first, then the bunker of an enemy or a teammate.
pub(crate) fn inspected(
    sim: &crate::SimResource,
    pid: PlayerId,
    ground: Option<(f32, f32)>,
    ray: Option<(Vec3, Vec3)>,
    low: Option<LowHit>,
) -> Option<EnemyInspectTarget> {
    let picked = input::inspect_pick(sim, pid, ground, ray);
    if matches!(picked, Some(EnemyInspectTarget::Squad(_) | EnemyInspectTarget::AlliedSquad(_))) {
        return picked;
    }
    let team = sim.world.players.get(pid as usize)?.team;
    match low.map(|low| low.id) {
        Some(StructureId::Building(id)) => match Known::to_team(&sim.world, team).building(id) {
            Some(b) if b.owner == pid => None,
            Some(b) if b.team == team => Some(EnemyInspectTarget::AlliedBuilding(id)),
            Some(_) => Some(EnemyInspectTarget::Building(id)),
            None => picked,
        },
        Some(StructureId::Defense(id)) if owns_defense(&sim.world, pid, id) => None,
        _ => picked,
    }
}

fn owns_defense(world: &SimWorld, pid: PlayerId, id: u32) -> bool {
    world.field_defenses.iter().any(|d| d.id == id && d.owner == pid && !d.destroyed)
}

/// Selects `id` alone if it is the player's own; whether it was.
pub(crate) fn select_own(world: &SimWorld, pid: PlayerId, ctrl: &mut PlayerControlState, id: StructureId) -> bool {
    match id {
        StructureId::Building(id) => {
            let own = world.buildings.iter().any(|b| b.id == id && b.owner == pid && input::building_selectable(b));
            if own {
                input::select_building(ctrl, id);
            }
            own
        }
        StructureId::Defense(id) => {
            let own = owns_defense(world, pid, id);
            if own {
                select_defense(ctrl, id);
            }
            own
        }
        StructureId::Module(_) => false,
    }
}

/// Selects field defence `id` alone.
pub(crate) fn select_defense(ctrl: &mut PlayerControlState, id: u32) {
    ctrl.selected.clear();
    ctrl.subselection_focus = None;
    ctrl.selected_building = None;
    ctrl.selected_defense = Some(id);
    ctrl.selected_beacon = None;
    ctrl.selected_abandoned_weapon = None;
    ctrl.selected_wreck = None;
    ctrl.selected_house = None;
    ctrl.human_playing_team0 = true;
}

/// The player's own bunker or gun position that a drag box over no squad of his takes: the one
/// nearest the middle of the box, of those it touches on the screen. Walls and wire are only
/// taken by a click.
pub(crate) fn in_box(
    known: Known,
    lib: Option<&UnitRenderLibrary>,
    pid: PlayerId,
    area: Rect,
    on_screen: impl Fn(Vec3) -> Option<Vec2>,
) -> Option<StructureId> {
    let world = known.world;
    let bunkers = world
        .buildings
        .iter()
        .filter(|b| b.owner == pid && b.kind == BuildingKind::BaseBunker && b.hp > 0.0)
        .map(|b| (StructureId::Building(b.id), bunker_hull(world, lib, b)));
    let guns = world
        .field_defenses
        .iter()
        .filter(|d| d.owner == pid && !d.destroyed && box_takes(d.kind))
        .map(|d| (StructureId::Defense(d.id), defense_hull(known, lib, d)));
    bunkers
        .chain(guns)
        .filter_map(|(id, hull)| {
            let corners = hull.corners().into_iter().map(&on_screen).collect::<Option<Vec<Vec2>>>()?;
            let seen = corners.iter().fold(Rect::EMPTY, |r, p| r.union_point(*p));
            (!seen.intersect(area).is_empty()).then(|| (id, seen.center().distance(area.center())))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}

fn box_takes(kind: FieldDefenseKind) -> bool {
    crate::defense_has_hp_bar(kind)
}

#[cfg(test)]
#[path = "structure_pick_tests.rs"]
mod tests;
