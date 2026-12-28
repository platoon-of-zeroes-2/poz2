//! What a team weapon's crew is doing with it, for the firing arc and the gunner's seat
//! (BUG-296).

use bevy::math::Vec2;
use poz2_sim::combat::at_gun_handling::AtGunPhase;
use poz2_sim::combat::team_weapon_crews::{PICKUP_REDEPLOY_MIN_SECS, team_weapon_teardown_secs};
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

/// How far the crew of `sq` is through taking its weapon down (0 to 1); `None` while it does
/// not. `alpha` is how far the drawn frame is from the last tick but one to the last.
///
/// The gun stands where it stood and faces where it faced for all of that time: the simulation
/// moves the squad only once it is over.
pub fn pack_progress(sq: &Squad, alpha: f32) -> Option<f32> {
    if sq.models == 0 || team_weapon_phase(sq) != TeamWeaponPhase::TearingDown {
        return None;
    }
    // Picking a gun up off the ground takes a while even when its drill has no teardown.
    let least = if sq.pickup_redeploy { PICKUP_REDEPLOY_MIN_SECS } else { 0.0 };
    let total = team_weapon_teardown_secs(sq).max(least);
    let left = sq.packup_timer_secs + (1.0 - alpha.clamp(0.0, 1.0)) / poz2_sim::SIM_TICK_HZ as f32;
    Some((1.0 - left / total.max(1.0e-3)).clamp(0.0, 1.0))
}

/// Where the two men who serve a gun stand round it, and the way it points. The simulation gives
/// a squad its marching places the moment it is ordered off, and its crew ran to them out from
/// behind a gun they still had to take down: they keep these until it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CrewStand {
    pub men: [Vec2; 2],
    /// Heading of the squad, and how far off it the barrel is swung (rad).
    pub yaw: f32,
    pub traverse: f32,
}

impl CrewStand {
    /// The stand of `sq` in this frame: `now` as long as the gun is up, what it `was` while it is
    /// taken down, none on the way.
    pub fn next(was: Option<Self>, sq: &Squad, now: impl FnOnce() -> Self) -> Option<Self> {
        match team_weapon_phase(sq) {
            TeamWeaponPhase::TearingDown => Some(was.unwrap_or_else(now)),
            TeamWeaponPhase::SetUp | TeamWeaponPhase::SettingUp => Some(now()),
            TeamWeaponPhase::Mobile => None,
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::m44_lane_b_input_tests::{squad_at, world};

    #[test]
    fn a_teardown_runs_from_nothing_to_the_end_without_a_jump() {
        let mut w = world();
        let id = squad_at(&mut w, 0, SquadRole::MachineGun, 0.0, 0.0);
        let sq = w.squads.get_mut(&id).unwrap();
        sq.retail_squad = "mg42_heavy_machine_gun_squad_mp".into();
        (sq.setup_progress, sq.packup_timer_secs) = (1.0, 0.0);
        assert_eq!(pack_progress(sq, 1.0), None);
        let total = team_weapon_teardown_secs(sq);
        assert!(total > 2.0, "{total}");
        sq.setup_progress = 0.0;
        sq.target_pos = Some((40.0, 0.0));
        let ticks = (total * poz2_sim::SIM_TICK_HZ as f32) as u32;
        let mut was = 0.0;
        for k in 0..ticks {
            sq.packup_timer_secs = total - k as f32 / poz2_sim::SIM_TICK_HZ as f32;
            for alpha in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let u = pack_progress(sq, alpha).expect("packing");
                assert!(u >= was && u - was < 0.02, "{was} -> {u} at {k}");
                was = u;
            }
        }
        assert!(was > 0.94, "{was}");
        // A gun off the ground takes the drill of its own model, or a while without one.
        sq.retail_squad = "m1910_maxim_heavy_machine_gun_squad_mp".into();
        (sq.packup_timer_secs, sq.pickup_redeploy) = (0.5, true);
        let drill = team_weapon_teardown_secs(sq);
        assert!(drill >= 1.5, "{drill}");
        assert!((pack_progress(sq, 1.0).unwrap() - (1.0 - 0.5 / drill)).abs() < 1e-3);
        sq.models = 0;
        assert_eq!(pack_progress(sq, 1.0), None);
    }

    #[test]
    fn a_crew_keeps_its_stand_until_the_gun_is_down() {
        let mut w = world();
        let id = squad_at(&mut w, 0, SquadRole::MachineGun, 0.0, 0.0);
        let sq = w.squads.get_mut(&id).unwrap();
        sq.retail_squad = "mg42_heavy_machine_gun_squad_mp".into();
        sq.setup_progress = 1.0;
        let at = |x: f32, yaw: f32| CrewStand { men: [Vec2::new(x, 0.0), Vec2::new(x, 1.0)], yaw, traverse: 0.2 };
        let up = CrewStand::next(None, sq, || at(1.0, 0.0));
        assert_eq!(up, Some(at(1.0, 0.0)));
        (sq.setup_progress, sq.packup_timer_secs, sq.target_pos) = (0.0, 2.0, Some((40.0, 0.0)));
        for flees in [false, true] {
            sq.retreating = flees;
            assert_eq!(CrewStand::next(up, sq, || at(5.0, 1.5)), up, "neither moves nor turns");
        }
        // Picked up off the ground: there was nobody at it before.
        assert_eq!(CrewStand::next(None, sq, || at(5.0, 1.5)), Some(at(5.0, 1.5)));
        sq.packup_timer_secs = 0.0;
        assert_eq!(CrewStand::next(up, sq, || at(5.0, 1.5)), None, "off they go");
    }
}
