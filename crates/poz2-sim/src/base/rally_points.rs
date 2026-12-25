//! Rally points set on production buildings.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{BuildingKind, PlayerId, SimWorld};

// ---------------------------------------------------------------------------------------
// 7. Rally points
// ---------------------------------------------------------------------------------------

impl SimWorld {
    /// [`crate::SimCommand::SetBuildingRallyPoint`] (and its older aliases): set a production
    /// structure's rally point. The building must exist, belong to `player_id` and train
    /// units (every base building but a base bunker); the point is clamped inside the
    /// playable map. Returns whether it was set.
    pub fn set_building_rally_point(
        &mut self,
        player_id: PlayerId,
        building_id: u32,
        x: f32,
        z: f32,
    ) -> bool {
        if !x.is_finite() || !z.is_finite() {
            return false;
        }
        let half_w = (self.playable_width * 0.5 - 1.0).max(1.0);
        let half_h = (self.playable_height * 0.5 - 1.0).max(1.0);
        let (x, z) = (x.clamp(-half_w, half_w), z.clamp(-half_h, half_h));
        let Some(b) = self
            .buildings
            .iter_mut()
            .find(|b| b.id == building_id && b.owner == player_id && b.hp > 0.0)
        else {
            return false;
        };
        if b.kind == BuildingKind::BaseBunker {
            return false;
        }
        b.rally_point = Some((x, z));
        true
    }
}
