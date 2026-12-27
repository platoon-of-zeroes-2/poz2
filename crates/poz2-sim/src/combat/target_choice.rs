//! Which enemy a weapon shoots, and when it changes its mind.
//!
//! Every retail weapon scores the enemies in reach by `weapon_bag/priority`: how surely it
//! penetrates them (`penetration`), how near they are (`distance`) and whether it is
//! shooting them already (`current_target`):
//!
//! | Weapon | penetration | current target | distance near / mid / far |
//! | --- | --- | --- | --- |
//! | rifles, machine guns | 2 | 8 | 60 / 25 / -10 |
//! | tank guns (Panzer IV, T-34, Sherman) | 40 | 3 | 1 / 1 / 1 |
//! | light autocannons (222, Luchs) | 10 | 3 | 1 / 1 / 1 |
//! | HE guns (StuG E, ISU-152 HE) | 1 to 5 | 3 | 1 / 1 / 1 |
//! | towed anti-tank guns | 140 | 8 | 6 / 3.5 / 1 |
//!
//! So a tank gun turns on the enemy tank it can hurt, not on the rifle squad that happens
//! to stand nearer; and any weapon stays on its target unless something of a better class
//! comes up or, for small arms, something much closer does.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{penetration_ratio, SimWorld, Squad, SquadId, WeaponStats};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The penetration priority a vehicle gun must keep after its chance to penetrate before it
/// takes a vehicle ahead of infantry: a Panzer IV (40) always does against a medium tank, a
/// 222 (10) only against what its 20 mm goes through.
pub const VEHICLE_FIRST_SCORE: f32 = 5.0;
/// `priority/penetration` of a tank gun whose weapon file is not at hand.
pub const DEFAULT_TANK_GUN_PRIORITY: f32 = 40.0;
/// A gun without a weapon file counts as a tank gun from this penetration (near) up.
const TANK_GUN_MIN_PENETRATION: f32 = 60.0;
/// Small arms let go of a target for one at most this share of the distance away ...
pub const CLOSER_THREAT_SHARE: f32 = 0.5;
/// ... and at least this much nearer (m).
pub const CLOSER_THREAT_MIN_M: f32 = 8.0;

/// What each weapon of each squad is shooting at.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TargetMemory {
    /// By [`crate::combat::soldier_fire_cycles::fire_key`].
    held: BTreeMap<u64, SquadId>,
}

impl TargetMemory {
    /// The squad weapon `key` last picked for itself.
    pub fn held(&self, key: u64) -> Option<SquadId> {
        self.held.get(&key).copied()
    }

    pub(crate) fn hold(&mut self, key: u64, target: Option<SquadId>) {
        match target {
            Some(t) => {
                self.held.insert(key, t);
            }
            None => {
                self.held.remove(&key);
            }
        }
    }

    /// Every entry, for the state hash.
    pub(crate) fn entries(&self) -> impl Iterator<Item = (u64, SquadId)> + '_ {
        self.held.iter().map(|(&k, &t)| (k, t))
    }
}

/// `weapon_bag/priority/penetration` of `w`, or what a gun like it authors.
fn penetration_priority(w: &WeaponStats) -> f32 {
    if w.penetration_priority > 0.0 {
        w.penetration_priority
    } else if w.is_cannon && w.pen_near >= TANK_GUN_MIN_PENETRATION {
        DEFAULT_TANK_GUN_PRIORITY
    } else {
        0.0
    }
}

/// Whether the gun of vehicle `shooter` takes a vehicle it can hurt before any infantry.
fn tank_gun(shooter: &Squad) -> bool {
    shooter.role.is_vehicle() && shooter.weapon.is_cannon && !shooter.weapon.is_mortar
}

/// The class a vehicle's gun puts `target`, `dist` metres off, in: 0 a vehicle it can hurt,
/// 1 anything else. Every other weapon has the one class (0), or the anti-tank order its
/// caller applies.
pub fn vehicle_gun_class(shooter: &Squad, target: &Squad, dist: f32) -> u8 {
    if !tank_gun(shooter) {
        return 0;
    }
    if !target.role.is_vehicle() {
        return 1;
    }
    // Any face may be the one it sees: the front is the least it can do.
    let chance = penetration_ratio(shooter.weapon.interp_penetration(dist), target.armor_front);
    u8::from(penetration_priority(&shooter.weapon) * chance.min(1.0) < VEHICLE_FIRST_SCORE)
}

/// The target to shoot: `held`, the one the weapon is on already (when it still can), or
/// `best`, the nearest of the best class. Both are `(squad, class, distance squared)`.
///
/// A better class always wins. Within a class a gun (`cannon`) stays where it is; small arms
/// turn only on someone much closer.
pub fn keep_or_switch(
    held: Option<(SquadId, u8, f32)>,
    best: Option<(SquadId, u8, f32)>,
    cannon: bool,
) -> Option<(SquadId, u8, f32)> {
    let (Some(h), Some(b)) = (held, best) else {
        return best;
    };
    if b.1 != h.1 {
        return if b.1 < h.1 { best } else { held };
    }
    let (dh, db) = (h.2.max(0.0).sqrt(), b.2.max(0.0).sqrt());
    let much_closer = !cannon && db <= dh * CLOSER_THREAT_SHARE && dh - db >= CLOSER_THREAT_MIN_M;
    if much_closer { best } else { held }
}

impl SimWorld {
    /// The enemy squad `squad_id`'s own weapon last picked for itself (HUD, tests).
    pub fn auto_target_of(&self, squad_id: SquadId) -> Option<SquadId> {
        self.target_memory
            .held(crate::combat::soldier_fire_cycles::fire_key(squad_id, None))
            .filter(|t| self.squads.contains_key(t))
    }

    /// Forget the targets of squads that are gone, and the targets that are.
    pub(crate) fn prune_target_memory(&mut self) {
        let squads = &self.squads;
        self.target_memory.held.retain(|k, t| {
            squads.contains_key(t) && squads.contains_key(&((*k >> 8) as SquadId))
        });
    }
}
