//! How a weapon is aimed and what its shots pass through, read from its own file.
//!
//! * `weapon_bag/behaviour`: `ignore_shot_blocking` (it may fire with no clear line) and
//!   `piercing` (the round itself goes through walls and houses).
//! * `weapon_bag/aim/post_firing_aim_time`: how long it stays on its target after a shot.
//! * `weapon_bag/tracking`: how far it lays to either side and its fire cone.
//!
//! A weapon that was never read from a file (the offline tables) has no [`WeaponHandling`];
//! what asks for one then goes by the tables of [`crate::vehicle_arcs`] and
//! [`crate::combat::shot_blockers`], which `live_` tests hold to the files.

use poz2_rgd::{RgdTable, RgdValue};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct WeaponHandling {
    /// `behaviour/ignore_shot_blocking`: hedgerows, walls and props on the line do not keep it
    /// from firing. True of everything lobbed and of a few guns that shoot through.
    pub ignore_shot_blocking: bool,
    /// `behaviour/piercing`: the shell flies on through what stands in its way ("smashing
    /// through any battlefield obstacle").
    pub piercing: bool,
    /// `aim/post_firing_aim_time` (s).
    pub post_firing_aim_secs: f32,
    /// `tracking/normal/max_left` and `max_right` (degrees, both positive): how far it lays to
    /// either side of where it rests.
    pub left_deg: f32,
    pub right_deg: f32,
    /// `tracking/fire_cone_angle` (degrees).
    pub fire_cone_deg: f32,
}

impl WeaponHandling {
    /// Out of a `weapon_bag`. `None` where the file names no tracking at all.
    pub fn read(weapon_bag: &RgdTable) -> Option<Self> {
        let num = |path: &[&str]| {
            weapon_bag
                .get_path(path)
                .and_then(RgdValue::as_f32)
                .filter(|v| v.is_finite())
        };
        let flag = |key: &str| {
            weapon_bag
                .get_path(&["behaviour", key])
                .and_then(RgdValue::as_bool)
                .unwrap_or(false)
        };
        let side = |key: &str| Some(num(&["tracking", "normal", key])?.abs().min(180.0));
        Some(Self {
            ignore_shot_blocking: flag("ignore_shot_blocking"),
            piercing: flag("piercing"),
            post_firing_aim_secs: num(&["aim", "post_firing_aim_time"]).unwrap_or(0.0).max(0.0),
            left_deg: side("max_left")?,
            right_deg: side("max_right")?,
            fire_cone_deg: num(&["tracking", "fire_cone_angle"]).unwrap_or(0.0).max(0.0),
        })
    }

    /// Whether it turns all the way round.
    pub fn all_round(&self) -> bool {
        self.left_deg >= 180.0 && self.right_deg >= 180.0
    }
}
