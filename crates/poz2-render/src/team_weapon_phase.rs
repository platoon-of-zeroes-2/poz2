//! What a team weapon's crew is doing with it, for the firing arc and the gunner's seat
//! (BUG-296).

use bevy::math::Vec2;
use poz2_sim::combat::at_gun_handling::AtGunPhase;
use poz2_sim::{Squad, SquadRole};

/// What the crew of a machine gun, AT gun or mortar is doing with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamWeaponPhase {
    /// Walking, retreating, wheeling a gun round, or carrying it.
    Mobile,
    /// Taking the weapon off its mount before a move.
    TearingDown,
    /// Standing at the new position and getting the weapon down.
    SettingUp,
    /// On its mount, ready to fire.
    SetUp,
}

/// Speed (m/s) above which a team weapon counts as walking.
const TEAM_WEAPON_WALK_SPEED: f32 = 0.05;

/// The [`TeamWeaponPhase`] of `sq`, from the sim's pack-up timer, orders and setup. An AT
/// gun follows `Squad::at_gun_motion_state`, whose carriage also wheels round on the spot
/// with its trails up before the crew drops them.
pub fn team_weapon_phase(sq: &Squad) -> TeamWeaponPhase {
    if sq.packup_timer_secs > 0.0 {
        return TeamWeaponPhase::TearingDown;
    }
    if sq.retreating || sq.target_pos.is_some() || sq.cur_speed > TEAM_WEAPON_WALK_SPEED {
        return TeamWeaponPhase::Mobile;
    }
    if sq.is_deployed() {
        return TeamWeaponPhase::SetUp;
    }
    let wheeling = sq.at_gun_motion_state().is_some_and(|g| g.phase == AtGunPhase::Mobile && g.carriage_pivoting);
    if wheeling { TeamWeaponPhase::Mobile } else { TeamWeaponPhase::SettingUp }
}

/// BUG-296: whether the firing arc of a team weapon may draw on the weapon itself: while it
/// is being set up and once it is set up, never during teardown or a walk. Mortars have no
/// arc, only range rings, which stay readable on the move.
pub fn team_weapon_arc_live(sq: &Squad) -> bool {
    !matches!(sq.role, SquadRole::MachineGun | SquadRole::AtGun)
        || matches!(team_weapon_phase(sq), TeamWeaponPhase::SettingUp | TeamWeaponPhase::SetUp)
}

/// `(left, forward)` of a body facing `yaw`, as a world `(x, z)` offset (the sim's sense:
/// forward is `(sin yaw, cos yaw)`).
pub fn body_to_world(local: Vec2, yaw: f32) -> Vec2 {
    let (s, c) = yaw.sin_cos();
    Vec2::new(local.x * c + local.y * s, -local.x * s + local.y * c)
}
