//! The satchel tossed *onto* a vehicle (BUG-684): the Penal Battalion's and the Cavalry
//! Riflemen's Anti-Vehicle Satchel Charge.
//!
//! Retail `satchel_charge_throw_ability_homing_mp` and `cavalry_at_satchel_charge_homing_mp`
//! take vehicles only (`has_unit_type "vehicle"`), and their projectile
//! (`satchel_charge_throw_at_mp`, `collision_type tp_homing`) follows the hull and lies on it
//! for `delay_detonate_time` 3.3 s. The sim aimed both at a point on the ground, from which
//! any vehicle drove away.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{GrenadePayload, SimWorld, SquadId};

/// Whether ability `stem` throws a satchel that follows its vehicle.
pub fn is_homing_satchel(stem: &str) -> bool {
    matches!(
        stem,
        "satchel_charge_throw_ability_homing_mp" | "cavalry_at_satchel_charge_homing_mp"
    )
}

/// Satchels meant for a vehicle.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HomingSatchels {
    /// Thrower still winding up -> the vehicle.
    winding_up: BTreeMap<SquadId, SquadId>,
    /// Satchel in the air or on the hull (`ActiveGrenade::id`) -> the vehicle.
    thrown: BTreeMap<u32, SquadId>,
}

impl SimWorld {
    /// `thrower` starts a throw: at `vehicle`, or (`None`) at the ground.
    pub(crate) fn aim_satchel(&mut self, thrower: SquadId, vehicle: Option<SquadId>) {
        match vehicle {
            Some(v) => self.homing_satchels.winding_up.insert(thrower, v),
            None => self.homing_satchels.winding_up.remove(&thrower),
        };
    }

    /// The throw of `thrower` left the hand as grenade `id`.
    pub(crate) fn release_satchel(&mut self, thrower: SquadId, id: u32) {
        if let Some(v) = self.homing_satchels.winding_up.remove(&thrower) {
            self.homing_satchels.thrown.insert(id, v);
        }
    }

    /// Satchels go where their vehicles go. One whose vehicle is gone stays where it was.
    pub(crate) fn step_homing_satchels(&mut self) {
        if self.homing_satchels.thrown.is_empty() {
            return;
        }
        let (grenades, squads) = (&mut self.grenades, &self.squads);
        self.homing_satchels.thrown.retain(|id, vehicle| {
            let satchel = grenades
                .iter_mut()
                .find(|g| g.id == *id && g.payload == GrenadePayload::SatchelCharge);
            let hull = squads.get(vehicle).filter(|v| v.models > 0);
            let (Some(g), Some(v)) = (satchel, hull) else {
                return false;
            };
            (g.target_x, g.target_z) = (v.x, v.z);
            true
        });
    }

    /// Mix the satchels into the state hash.
    pub(crate) fn hash_homing_satchels(&self, h: &mut u64) {
        let s = &self.homing_satchels;
        for (a, b) in s.winding_up.iter().chain(&s.thrown) {
            for v in [u64::from(*a), u64::from(*b)] {
                *h = (*h ^ v).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
    }
}
