//! Who is a real sniper.
//!
//! Three squads of the roster sit in the sniper's place of an army without being one: the
//! US Pathfinders, the I&R Pathfinders and the OKW Jäger Light Infantry are recon squads of
//! ordinary riflemen. Their scoped rifles carry the retail `soldier_sniped` critical with a
//! health share of their own (`pathfinder_m1garand_scope_mp` 40%,
//! `jaeger_light_recon_g43` 75%, [`crate::WeaponStats::snipe_health_frac`]): a hit on a
//! healthy man only wounds him. Only a sniper team kills whatever it hits.
//!
//! A sniper aims before his first shot (retail `ready_aim_time` 1.0 s and `fire_aim_time` 1.5 s
//! for the Mosin, the G43 and the Boys rifle), and again whenever he has
//! walked. His shot slows the team to three quarters of its pace for 2.5 s
//! (`fire/on_fire_actions`: `speed_maximum_modifier` 0.75, not on the retreat).

use crate::combat::soldier_fire_cycles::fire_key;
use crate::stats::WeaponStats;
use crate::{SimWorld, Squad, SquadRole, SIM_TICK_HZ};

/// `on_fire_actions/../timed_action/duration` and `speed_maximum_modifier/value`.
pub const SHOT_SLOW_TICKS: u64 = 5 * SIM_TICK_HZ as u64 / 2;
pub const SHOT_SPEED_MULT: f32 = 0.75;

/// Whether `w` is a sniper's rifle: its hit is the `soldier_sniped`
/// critical.
pub fn is_sniper_rifle(w: &WeaponStats) -> bool {
    w.snipe_only || w.weapon_stem.contains("sniper")
}

impl SimWorld {
    /// Pace of sniper `sq` just after a shot.
    pub(crate) fn sniper_shot_speed_mult(aim: &std::collections::BTreeMap<u64, super::handheld_at::LauncherAim>, sq: &Squad, tick: u64) -> f32 {
        let slowed = is_sniper_rifle(&sq.weapon)
            && !sq.retreating
            && aim
                .get(&fire_key(sq.id, None))
                .and_then(|a| a.fired_tick)
                .is_some_and(|t| tick.saturating_sub(t) < SHOT_SLOW_TICKS);
        if slowed { SHOT_SPEED_MULT } else { 1.0 }
    }
}

impl Squad {
    /// Whether this squad is a sniper whose every hit on a soldier kills him: the Soviet,
    /// Ostheer and British sniper squads, never the recon squads that share
    /// [`SquadRole::Sniper`] with them.
    pub fn is_true_sniper(&self) -> bool {
        if self.role != SquadRole::Sniper {
            return false;
        }
        if self.retail_squad.is_empty() {
            // No retail blueprint behind it: a sniper works alone or with one spotter.
            self.max_models <= 2
        } else {
            self.retail_squad.contains("sniper")
        }
    }
}
