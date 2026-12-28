//! Placing the US Forces' beacons: the Major's retreat point and the Pathfinders' radio beacon.
//! While one is armed its beacon stands under the cursor over a thin ring, green where it may
//! go and red where not. The sim sets the Major's point where he stands, so a click farther off
//! walks him there first; the Pathfinders walk to theirs and plant it. Round the radio beacon
//! lie the ring it reinforces and sees to and, fainter, the one it finds hidden enemies in.

use bevy::prelude::*;
use poz2_sim::base::reinforcement_points::OFFICER_RETREAT_POINT_STEM;
use poz2_sim::{RADIO_BEACON_DETECTION_RADIUS_M, RADIO_BEACON_REINFORCE_RADIUS_M};
use poz2_sim::{PlayerId, SimCommand, SimWorld, SquadId};

use crate::input::{self, PlayerControlState};
use crate::ice_surface::SurfaceHeight;
use crate::reticle::{ReticleCanvas, ReticleSprite};
use crate::units::{UnitArtKind, UnitRenderLibrary};
use crate::{GroundBox, PlacementGhostSite, line_piece_open, structure_seat};

/// A click this close (m) to the Major sets the point where he stands.
const WHERE_HE_STANDS_M: f32 = 2.0;
/// Inner and outer radius (m) of the ring on the ground.
pub(crate) const BEACON_RING_M: (f32, f32) = (1.55, 1.8);

pub(crate) fn is_retreat_point(stem: &str) -> bool {
    stem == OFFICER_RETREAT_POINT_STEM
}

/// The Major whose retreat point is armed.
fn armed_major(ctrl: &PlayerControlState) -> Option<SquadId> {
    ctrl.arm_kit_ability.as_ref().filter(|(_, stem, ..)| is_retreat_point(stem)).map(|(id, ..)| *id)
}

/// Whether the Major may set his point at `(x, z)`: open ground he can stand on.
fn point_open(world: &SimWorld, x: f32, z: f32) -> bool {
    line_piece_open(world, GroundBox { x, z, ax: 1.0, az: 0.0, half_len: 0.8, half_width: 0.5 })
}

/// The orders of a click at `(x, z)` with the Major's retreat point armed; `None` where it
/// cannot stand.
pub(crate) fn retreat_point_commands(world: &SimWorld, major: SquadId, x: f32, z: f32) -> Option<Vec<SimCommand>> {
    let sq = world.squads.get(&major)?;
    if (sq.x - x).hypot(sq.z - z) <= WHERE_HE_STANDS_M {
        return Some(vec![input::kit_ground_command(major, OFFICER_RETREAT_POINT_STEM, sq.x, sq.z)]);
    }
    point_open(world, x, z).then(|| {
        vec![
            SimCommand::Move { squad_id: major, x, z, facing: None },
            SimCommand::Queued(Box::new(input::kit_ground_command(major, OFFICER_RETREAT_POINT_STEM, x, z))),
        ]
    })
}

/// The beacon under the cursor while one is being placed.
pub(crate) fn beacon_ghost_site(
    world: &SimWorld,
    pid: PlayerId,
    ctrl: &PlayerControlState,
    unit_lib: &UnitRenderLibrary,
) -> Option<PlacementGhostSite> {
    let at = input::aim_ground(world, ctrl)?;
    let valid = if let Some(major) = armed_major(ctrl) {
        retreat_point_commands(world, major, at.x, at.z).is_some()
    } else if ctrl.arm_radio_beacon {
        input::radio_beacon_command(world, pid, &ctrl.selected, at.x, at.z).is_some()
    } else {
        return None;
    };
    let art = UnitArtKind::UsfRadioBeacon;
    let seat = structure_seat(world, unit_lib, art, (at.x, at.z, 0.0));
    Some(PlacementGhostSite {
        art,
        index: 0,
        x: at.x,
        z: at.z,
        y: seat.translation.y,
        rotation: seat.rotation,
        scale: Vec3::ONE,
        offset: Vec3::ZERO,
        valid,
        pit: None,
    })
}

/// The rings on the ground round the beacon at `site`: green where it may stand, else red.
pub(crate) fn draw_beacon_rings(ink: &mut ReticleCanvas, world: &SimWorld, ctrl: &PlayerControlState, site: &PlacementGhostSite) {
    let sprite = if site.valid { ReticleSprite::RingGreen } else { ReticleSprite::RingRed };
    let ground = |x: f32, z: f32| world.surface_at(x, z);
    let at = Vec2::new(site.x, site.z);
    let (inner, outer) = BEACON_RING_M;
    ink.rim(sprite, &ground, at, inner, outer, 0.8);
    if ctrl.arm_radio_beacon {
        for (radius, width, alpha) in
            [(RADIO_BEACON_REINFORCE_RADIUS_M, 0.7, 0.75), (RADIO_BEACON_DETECTION_RADIUS_M, 0.4, 0.35)]
        {
            ink.rim(sprite, &ground, at, radius - width, radius, alpha);
        }
    }
}

/// What a click does while the Pathfinders' radio beacon is armed.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RadioBeaconClick {
    /// Nothing was clicked.
    Aiming,
    /// A right click: put away.
    Cancelled,
    /// The Pathfinders go there and plant it.
    Plant(SimCommand),
    /// It cannot stand there; it stays under the cursor.
    Blocked,
}

/// One frame of placing the radio beacon, with the ground `at` under the cursor.
pub(crate) fn radio_beacon_click(
    world: &SimWorld,
    pid: PlayerId,
    ctrl: &mut PlayerControlState,
    left: bool,
    right: bool,
    at: Option<(f32, f32)>,
) -> RadioBeaconClick {
    if right {
        ctrl.arm_radio_beacon = false;
        return RadioBeaconClick::Cancelled;
    }
    let Some((x, z)) = at.filter(|_| left) else { return RadioBeaconClick::Aiming };
    match input::radio_beacon_command(world, pid, &ctrl.selected, x, z) {
        Some(cmd) => {
            ctrl.arm_radio_beacon = false;
            RadioBeaconClick::Plant(cmd)
        }
        None => RadioBeaconClick::Blocked,
    }
}

#[cfg(test)]
#[path = "beacon_ghost_tests.rs"]
mod tests;
