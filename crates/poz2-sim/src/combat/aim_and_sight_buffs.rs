//! Aimed-fire buffs and the SU-85's Focused Sight cone.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::*;

/// Tracking (`su76_su85_zis3_53k_isu152_infantry_tracking_mp`): `sight_radius` x1.4 for 20 s.
pub const TRACKING_SIGHT_MULT: f32 = 1.4;
/// Take Aim! (`m1_atgun_take_aim_ability`): `sight_radius` x1.75 and weapon range +10 for 20 s.
pub const TAKE_AIM_SIGHT_MULT: f32 = 1.75;
pub const TAKE_AIM_RANGE_ADD_M: f32 = 10.0;
/// Vickers Take Aim (`vickers_take_aim_mp`): accuracy x1.15, range +7, reload x0.5,
/// penetration +6 for 30 s.
pub const VICKERS_TAKE_AIM_RANGE_ADD_M: f32 = 7.0;

/// SU-85 Focused Sight (`cone_los_toggle_ability_mp`): `sight_cone_angle` x0.0675 of the
/// 360° package (24.3° in all, ±12.15°), `sight_radius` +30, `speed_maximum` x0.5. The
/// retail sight package keeps all-round sight inside `cone_start_radius` 5 m.
pub const FOCUSED_SIGHT_RANGE_ADD_M: f32 = 30.0;
pub const FOCUSED_SIGHT_SPEED_MULT: f32 = 0.5;
/// Retail stem of the SU-85 Focused Sight toggle.
pub const FOCUSED_SIGHT_STEM: &str = "cone_los_toggle_ability_mp";

// ------------------------------------------------------------------ sight

/// Retail buff of a sight / aim ability by stem (Milestone 26), when it has one:
/// Tracking, Take Aim! and the Vickers' Take Aim.
pub(crate) fn retail_aim_buff(stem: &str) -> Option<KitBuffProfile> {
    let n = KitBuffProfile::NEUTRAL;
    let key = stem.to_ascii_lowercase();
    if key.contains("tracking") && !key.contains("p47") {
        Some(KitBuffProfile {
            vision_mult: TRACKING_SIGHT_MULT,
            ..n
        })
    } else if key.contains("vickers_take_aim") {
        Some(KitBuffProfile {
            accuracy: 1.15,
            cooldown: 0.5,
            range_add: VICKERS_TAKE_AIM_RANGE_ADD_M,
            ..n
        })
    } else if key.contains("take_aim") {
        Some(KitBuffProfile {
            vision_mult: TAKE_AIM_SIGHT_MULT,
            range_add: TAKE_AIM_RANGE_ADD_M,
            ..n
        })
    } else {
        None
    }
}

impl SimWorld {
    /// Turn Focused Sight on: speed x0.5, sight +30 m in a ±12° cone, 5 m elsewhere.
    pub(crate) fn start_focused_sight(&mut self, squad_id: SquadId) {
        self.m26.focused_sight.insert(squad_id);
    }

    pub(crate) fn stop_focused_sight(&mut self, squad_id: SquadId) {
        self.m26.focused_sight.remove(&squad_id);
    }
}
