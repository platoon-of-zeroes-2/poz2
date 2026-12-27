//! Who is a real sniper.
//!
//! Three squads of the roster sit in the sniper's place of an army without being one: the
//! US Pathfinders, the I&R Pathfinders and the OKW Jäger Light Infantry are recon squads of
//! ordinary riflemen. Their scoped rifles carry the retail `soldier_sniped` critical with a
//! health share of their own (`pathfinder_m1garand_scope_mp` 40%,
//! `jaeger_light_recon_g43` 75%, [`crate::WeaponStats::snipe_health_frac`]): a hit on a
//! healthy man only wounds him. Only a sniper team kills whatever it hits.

use crate::{Squad, SquadRole};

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
