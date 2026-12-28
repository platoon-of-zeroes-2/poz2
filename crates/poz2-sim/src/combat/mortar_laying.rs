//! A mortar swings its tube round, sights and drops the round before the first shell flies.
//!
//! Retail mortars track at `tracking/normal/speed_horizontal` (90 degrees a second, the 120 mm
//! HM-38 18), fire inside a `fire_cone_angle` of 20 degrees, and put `ready_aim_time`,
//! `fire_aim_time` and `fire/wind_up` before a shell: about 2.8 s for the 81 mm tubes, 3.3 s for
//! the HM-38. The time between shells already held them; the first shell at a new target flew
//! the moment a mortar was down.

use poz2_map::portable_math::PortableMath;

use super::handheld_at::first_aim_secs;
use crate::vehicles::vehicle_facing::{face_or_turn, vehicle_casemate_half_arc_rad};
use crate::{wrap_angle, SimWorld, SquadId, SIM_DT};

/// Half of `tracking/fire_cone_angle` 20.
const FIRE_HALF_CONE_DEG: f32 = 10.0;
/// `speed_horizontal` of the medium mortars, for a weapon that names none.
const DEFAULT_TRAVERSE_DEG_PER_SEC: f32 = 90.0;

impl SimWorld {
    /// Lay the mortar of squad `id` on `(x, z)` for this tick; `true` once its shell flies.
    pub(crate) fn mortar_lays_on(&mut self, id: SquadId, x: f32, z: f32) -> bool {
        let Some(sq) = self.squads.get_mut(&id) else {
            return false;
        };
        let yaw = (x - sq.x).patan2(z - sq.z);
        let cone = FIRE_HALF_CONE_DEG.to_radians();
        let half = if sq.role.is_vehicle() {
            vehicle_casemate_half_arc_rad(sq).map_or(cone, |h| h.max(cone))
        } else {
            cone
        };
        if wrap_angle(yaw - sq.facing_yaw).abs() > half {
            if sq.role.is_vehicle() {
                face_or_turn(sq, yaw);
            } else {
                let rate = match sq.weapon.traverse_deg_per_sec {
                    r if r > 0.0 => r,
                    _ => DEFAULT_TRAVERSE_DEG_PER_SEC,
                };
                let step = rate.to_radians() * SIM_DT;
                let delta = wrap_angle(yaw - sq.facing_yaw).clamp(-step, step);
                sq.facing_yaw = wrap_angle(sq.facing_yaw + delta);
                sq.turret_yaw = sq.facing_yaw;
            }
            self.lose_aim(id, None);
            return false;
        }
        let secs = first_aim_secs(&sq.weapon) + sq.weapon.wind_up_secs.max(0.0);
        self.holds_aim(id, None, secs)
    }
}
