//! A capture point as the viewing team knows it.
//!
//! The simulation knows every capture as it happens. Until M87 the ring, the dial, the flag,
//! the victory stars and the minimap all drew it straight from there, so an enemy taking a
//! point under the fog of war showed his arc and gave himself away. As in retail a team now
//! sees who *holds* a point at all times, and how a capture is getting on only while it sees
//! the point or is in the circle itself: under the fog a held point stands at full, a neutral
//! one at nothing, until it changes hands or somebody looks.

use poz2_sim::{CapturePoint, SimWorld};

use crate::SimResource;

/// Whether `viewer` may know how the capture of `pt` is getting on: the observer (`None`)
/// always, a team while it holds the point, works on it, contests it, or sees its ground.
pub(crate) fn capture_seen(world: &SimWorld, pt: &CapturePoint, viewer: Option<u8>) -> bool {
    let Some(team) = viewer else { return true };
    pt.owner_team == Some(team)
        || pt.capturing_team == Some(team)
        || pt.contested
        || world.is_point_visible_to_team(team, pt.x, pt.z)
}

/// `pt` as `viewer` knows it: itself, or at rest with its holder while the capture is hidden
/// ([`capture_seen`]). Everything that draws a point's progress reads it through here.
pub(crate) fn point_as_seen(world: &SimWorld, pt: &CapturePoint, viewer: Option<u8>) -> CapturePoint {
    let at_rest = if pt.owner_team.is_some() { 1.0 } else { 0.0 };
    let mut seen = pt.clone();
    // A point at rest has nothing to hide, which spares the sight test on most of them.
    let resting = pt.capturing_team.is_none() && !pt.contested && pt.capture_progress == at_rest;
    if !resting && !capture_seen(world, pt, viewer) {
        seen.capturing_team = None;
        seen.contested = false;
        seen.capture_progress = at_rest;
    }
    seen
}

impl SimResource {
    /// `pt` as the current point of view knows it ([`point_as_seen`]).
    pub(crate) fn point_as_seen(&self, pt: &CapturePoint) -> CapturePoint {
        point_as_seen(&self.world, pt, crate::pov_team(self.fog_pov))
    }

    /// Whether the current point of view may know that a squad works on point `id`.
    pub(crate) fn capture_seen(&self, id: poz2_sim::PointId) -> bool {
        let viewer = crate::pov_team(self.fog_pov);
        self.world.points.iter().find(|p| p.id == id).is_none_or(|pt| capture_seen(&self.world, pt, viewer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use poz2_sim::{PointKind, SquadRole};

    fn world_with(owner: Option<u8>, capturing: Option<u8>, progress: f32) -> SimWorld {
        let mut world = SimWorld::from_map(crate::fog::tests::flat_map(), 7);
        world.squads.clear();
        world.points = vec![CapturePoint {
            id: 5,
            kind: PointKind::Fuel,
            x: 0.0,
            z: 0.0,
            sector_id: 3,
            owner_team: owner,
            capture_progress: progress,
            capturing_team: capturing,
            contested: false,
        }];
        world
    }

    fn seen(world: &SimWorld, viewer: Option<u8>) -> (Option<u8>, Option<u8>, f32) {
        let p = point_as_seen(world, &world.points[0], viewer);
        (p.owner_team, p.capturing_team, p.capture_progress)
    }

    #[test]
    fn m87_an_enemy_capture_under_the_fog_shows_nothing_until_the_point_flips() {
        let mut world = world_with(None, Some(1), 0.6);
        assert!(!world.is_point_visible_to_team(0, 0.0, 0.0), "the point lies in the fog");
        assert_eq!(seen(&world, Some(0)), (None, None, 0.0), "a neutral point at rest");
        // The team that takes it and the observer see it all.
        assert_eq!(seen(&world, Some(1)), (None, Some(1), 0.6));
        assert_eq!(seen(&world, None), (None, Some(1), 0.6));
        // It flips: whose it is now is never hidden, what is left to fill still is.
        world.points[0].owner_team = Some(1);
        assert_eq!(seen(&world, Some(0)), (Some(1), None, 1.0));
    }

    #[test]
    fn m87_sight_of_the_point_brings_the_capture_back() {
        let mut world = world_with(None, Some(1), 0.6);
        let id = world.spawn_squad(0, SquadRole::LineInfantry).expect("squad");
        let sq = world.squads.get_mut(&id).unwrap();
        (sq.x, sq.z) = (0.0, 14.0);
        assert!(world.is_point_visible_to_team(0, 0.0, 0.0));
        assert_eq!(seen(&world, Some(0)), (None, Some(1), 0.6));
    }

    #[test]
    fn m87_our_own_points_and_captures_are_always_known() {
        // The enemy drains our point: a held point sees its own ground.
        assert_eq!(seen(&world_with(Some(0), Some(1), 0.4), Some(0)), (Some(0), Some(1), 0.4));
        // We drain theirs.
        assert_eq!(seen(&world_with(Some(1), Some(0), 0.4), Some(0)), (Some(1), Some(0), 0.4));
        let mut both = world_with(Some(1), None, 0.4);
        both.points[0].contested = true;
        assert!(point_as_seen(&both, &both.points[0], Some(0)).contested, "our squad stands in the circle");
    }

    #[test]
    fn m87_ring_flag_and_dial_of_a_hidden_capture_stand_still() {
        let world = world_with(Some(1), Some(1), 0.5);
        let pt = point_as_seen(&world, &world.points[0], Some(0));
        let dial = crate::gui::capture_point_decorator_view(&pt, 0, 0.3);
        assert!(!dial.active && dial.pulse == 0.0 && dial.progress == 1.0);
        assert_eq!(crate::flag_hoist_meters(pt.capture_progress), crate::flag_hoist_meters(1.0));
        let neutral = world_with(None, Some(1), 0.5);
        let pt = point_as_seen(&neutral, &neutral.points[0], Some(0));
        assert_eq!(crate::capture_points::FlagSide::of(&pt, 0), crate::capture_points::FlagSide::Neutral);
        assert_eq!(crate::capture_flag_look(&neutral, &pt, 0, 0, false).emblem, crate::FlagEmblem::None);
    }
}
