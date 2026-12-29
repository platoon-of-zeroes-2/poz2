//! PT-23: an S-mine field as its own side reads it on the ground.
//!
//! While it is being placed, the whole strip is drawn mine by mine: sixteen mines in four
//! segments, inside the edge its warning signs will stand on. Once ordered, the owner's side
//! keeps a faint mark on every mine still in the ground and a fainter one where the engineers
//! have yet to dig. The enemy gets neither, until he finds the field.

use bevy::prelude::*;
use poz2_sim::{FieldDefenseKind, SMINE_FIELD_SQUARES, SMINE_MINES_PER_SQUARE, SMINE_SQUARE_SPACING_M, SimWorld, TeamId};

use crate::input::{self, PlacementMode, PlayerControlState};
use crate::reticle::{ReticleCanvas, ReticleSprite, ReticleTone};
use crate::ice_surface::SurfaceHeight as _;
use crate::{SimResource, pov_team};

/// Half the width of the strip (m).
const SMINE_HALF_WIDTH_M: f32 = SMINE_SQUARE_SPACING_M * 0.5;

/// Radius (m) of the mark on one mine.
pub(crate) const MINE_MARK_M: f32 = 0.55;
/// Opacity of a mine being placed, one in the ground, and one still to be dug in.
const PLACING_ALPHA: f32 = 0.95;
const LAID_ALPHA: f32 = 0.40;
const PLANNED_ALPHA: f32 = 0.20;

/// The segments `(x, z, yaw)` of the S-mine field under the cursor: along the drag, or before
/// it the way a plain click would lay them. `None` when no S-mine field is being placed.
pub(crate) fn placing_squares(world: &SimWorld, ctrl: &PlayerControlState) -> Option<Vec<(f32, f32, f32)>> {
    if ctrl.mode != PlacementMode::BuildDefense(FieldDefenseKind::SMineField) {
        return None;
    }
    if !ctrl.defense_drag_segments.is_empty() {
        return Some(ctrl.defense_drag_segments.clone());
    }
    let at = input::aim_ground(world, ctrl)?;
    let builder = input::defense_builder_id(world, &ctrl.focus_order()).and_then(|id| world.squads.get(&id)).map(|s| (s.x, s.z));
    let yaw = input::smine_field_yaw((at.x, at.z), (at.x, at.z), builder);
    Some(input::smine_field_squares((at.x, at.z), yaw))
}

/// Every mine of the field `squares` describe.
pub(crate) fn placing_mines(squares: &[(f32, f32, f32)]) -> Vec<(f32, f32)> {
    let Some(&(x, z, yaw)) = squares.first() else { return Vec::new() };
    (0..SMINE_FIELD_SQUARES)
        .flat_map(|sq| (0..SMINE_MINES_PER_SQUARE).map(move |m| poz2_sim::smine_position(x, z, yaw, sq, m)))
        .collect()
}

/// Corners of the ground a field on `squares` covers, in order round it.
pub(crate) fn placing_corners(squares: &[(f32, f32, f32)]) -> Option<[Vec2; 4]> {
    let (&(ax, az, yaw), &(bx, bz, _)) = (squares.first()?, squares.last()?);
    let (dx, dz) = poz2_sim::defense_axis(yaw);
    let along = Vec2::new(dx, dz) * SMINE_HALF_WIDTH_M;
    let (nx, nz) = poz2_sim::defense_normal(yaw);
    let across = Vec2::new(nx, nz) * SMINE_HALF_WIDTH_M;
    let (a, b) = (Vec2::new(ax, az) - along, Vec2::new(bx, bz) + along);
    Some([a - across, b - across, b + across, a + across])
}

/// What of a mine in the ground a viewer is shown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MineMark {
    pub x: f32,
    pub z: f32,
    pub alpha: f32,
    /// An enemy's mine this viewer's side has found.
    pub hostile: bool,
}

/// The mines `viewer` (`None`: an observer) is shown marks for: his side's, laid or still to be
/// dug, and the laid ones of an enemy field his side has found.
pub(crate) fn mine_marks(world: &SimWorld, viewer: Option<TeamId>) -> Vec<MineMark> {
    let fields = match viewer {
        Some(team) => world.minefields_known_to(team),
        None => world.field_defenses.iter().filter_map(|d| world.minefield_layout(d.id)).collect(),
    };
    let mut out = Vec::new();
    for f in fields {
        let hostile = viewer.is_some_and(|v| v != f.team);
        for sq in f.squares.iter().filter(|sq| sq.laid || !hostile) {
            let alpha = if sq.laid { LAID_ALPHA } else { PLANNED_ALPHA };
            out.extend(sq.mines.iter().map(|&(x, z)| MineMark { x, z, alpha, hostile }));
        }
    }
    out
}

pub(crate) fn draw_minefield_marks(sim: Res<SimResource>, ctrl: Res<PlayerControlState>, mut ink: ResMut<ReticleCanvas>) {
    let world = &sim.world;
    let ground = |x: f32, z: f32| world.surface_at(x, z);
    for m in mine_marks(world, pov_team(sim.fog_pov)) {
        let ring = if m.hostile { ReticleSprite::RingRed } else { ReticleSprite::RingGreen };
        ink.rim(ring, &ground, Vec2::new(m.x, m.z), MINE_MARK_M * 0.62, MINE_MARK_M, m.alpha);
    }
    let Some(squares) = placing_squares(world, &ctrl) else { return };
    for (x, z) in placing_mines(&squares) {
        let at = Vec2::new(x, z);
        ink.rim(ReticleSprite::RingGreen, &ground, at, MINE_MARK_M * 0.62, MINE_MARK_M, PLACING_ALPHA);
        ink.sprite(ReticleSprite::DotWhite, &ground, at, Vec2::X, MINE_MARK_M * 0.8, MINE_MARK_M * 0.8, PLACING_ALPHA);
    }
    if let Some(corners) = placing_corners(&squares) {
        ink.lane(&ground, corners, ReticleTone::Support);
    }
}
