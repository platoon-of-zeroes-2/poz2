//! Hand-held anti-tank launchers: the aim before a rocket, and one reload clock per tube.
//!
//! The M9 Bazooka, the Panzerschreck and the PIAT are single-shot launchers. Retail fires
//! them on `aim/ready_aim_time` (raising the launcher, 0.625 s), `aim/fire_aim_time`
//! (0.625 s) and `reload/duration` (Bazooka and PIAT 5.75 s, Panzerschreck 7.75 s;
//! `cooldown/duration` 0), so rockets from one tube follow each other after:
//!
//! | launcher | fire aim + reload | first rocket at a new target |
//! | --- | --- | --- |
//! | M9 Bazooka, PIAT | 6.375 s | 1.25 s |
//! | Panzerschreck | 8.375 s | 1.25 s |
//!
//! Three ways around those times are closed here:
//!
//! * A loaded launcher fired the tick a target came into range. It is raised and aimed first
//!   ([`SimWorld::launcher_takes_aim`]).
//! * Attack Ground ran on the rifles' clock and normal fire on the launcher's own, so a rocket
//!   at the ground and one at a tank could follow each other with no reload. Both now use the
//!   launcher's clock ([`SimWorld::ground_launcher_ready`], [`SimWorld::ground_launcher_fired`]).
//! * A volley at a structure counted every tube in the squad, also the ones still being
//!   reloaded ([`SimWorld::launchers_loaded`], [`SimWorld::launchers_fired_at_structure`]).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use serde::{Deserialize, Serialize};

use crate::combat::snipers::is_sniper_rifle;
use crate::combat::soldier_fire_cycles::{FIRE_READY_EPS, fire_key, per_soldier_shooters, tick_cycle};
use crate::stats::WeaponStats;
use crate::{SIM_DT, SimWorld, Squad, SquadId};

/// A clock this low (s) is up for a ground shot, which comes before the slot weapons' clocks
/// tick in the same step.
const GROUND_READY_SECS: f32 = SIM_DT + FIRE_READY_EPS;

/// Ticks a target may be out of sight before the launcher has to be raised again.
const AIM_GRACE_TICKS: u64 = 2;

/// One squad launcher's aim.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct LauncherAim {
    /// Seconds spent aiming at the present target.
    pub aimed_secs: f32,
    /// Last tick it was held on a target.
    pub last_aim_tick: u64,
    /// Until this tick the squad is still in the engagement of its last rocket: the reload
    /// cycle it waited out already holds the next aim.
    pub engaged_until: u64,
    /// Last tick it fired.
    #[serde(default)]
    pub fired_tick: Option<u64>,
}

/// Whether `w` is a hand-held rocket or bomb launcher (Bazooka, Panzerschreck, PIAT).
pub fn is_handheld_launcher(w: &WeaponStats) -> bool {
    ["bazooka", "panzerschreck", "piat_"]
        .iter()
        .any(|k| w.weapon_stem.contains(k))
        && !w.is_cannon
        && !w.is_mortar
}

/// Seconds from sighting a target to the first rocket: `ready_aim_time + fire_aim_time`.
pub fn first_aim_secs(w: &WeaponStats) -> f32 {
    w.ready_aim_time_secs.max(0.0) + w.aim_time_secs.max(0.0)
}

/// The slot weapon Attack Ground fires, as [`crate::combat::attack_ground::attack_ground_weapon`]
/// picks it. `None`: the squad's own weapon.
pub(crate) fn ground_slot(sq: &Squad) -> Option<usize> {
    if sq.role.is_vehicle() || sq.weapon.pen_near >= 60.0 {
        return None;
    }
    sq.slot_weapons
        .iter()
        .position(|w| w.weapon.pen_near >= 60.0 && w.carriers > 0)
}

impl SimWorld {
    /// Hold weapon `slot` of squad `id` on its target for this tick; `true` once it may fire.
    /// Always `true` for anything but an infantry squad's launcher or a sniper's rifle. Call it
    /// only when the weapon is loaded, in range and bearing.
    pub(crate) fn launcher_takes_aim(
        &mut self,
        id: SquadId,
        slot: Option<usize>,
        w: &WeaponStats,
    ) -> bool {
        if !(is_handheld_launcher(w) || is_sniper_rifle(w))
            || !self.squads.get(&id).is_some_and(|s| s.role.is_infantry())
        {
            return true;
        }
        self.holds_aim(id, slot, first_aim_secs(w))
    }

    /// Hold weapon `slot` of squad `id` on its target for this tick; `true` once it has been
    /// there for `secs`, or is still in the engagement of its last shot.
    pub(crate) fn holds_aim(&mut self, id: SquadId, slot: Option<usize>, secs: f32) -> bool {
        let tick = self.tick;
        let aim = self.m52.launcher_aim.entry(fire_key(id, slot)).or_default();
        if tick <= aim.engaged_until {
            return true;
        }
        if tick.saturating_sub(aim.last_aim_tick) > AIM_GRACE_TICKS {
            aim.aimed_secs = 0.0;
        }
        aim.last_aim_tick = tick;
        if aim.aimed_secs + 1e-4 >= secs {
            return true;
        }
        aim.aimed_secs += SIM_DT;
        false
    }

    /// Weapon `slot` of squad `id` fired and is loaded and aimed again in `cycle_secs`.
    pub(crate) fn launcher_fired(
        &mut self,
        id: SquadId,
        slot: Option<usize>,
        w: &WeaponStats,
        cycle_secs: f32,
    ) {
        if is_handheld_launcher(w) || is_sniper_rifle(w) {
            self.aimed_shot_fired(id, slot, cycle_secs);
        }
    }

    /// Weapon `slot` of squad `id` fired; its next shot, aim and all, is `cycle_secs` away.
    pub(crate) fn aimed_shot_fired(&mut self, id: SquadId, slot: Option<usize>, cycle_secs: f32) {
        let ticks = (cycle_secs.max(0.0) / SIM_DT).ceil() as u64;
        let until = self.tick + ticks + AIM_GRACE_TICKS;
        let aim = self.m52.launcher_aim.entry(fire_key(id, slot)).or_default();
        aim.engaged_until = aim.engaged_until.max(until);
        aim.aimed_secs = 0.0;
        aim.fired_tick = Some(self.tick);
    }

    /// Weapon `slot` of squad `id` came off its target (the squad walked, the tube swings round):
    /// it is raised and aimed anew before the next shot.
    pub(crate) fn lose_aim(&mut self, id: SquadId, slot: Option<usize>) {
        if let Some(aim) = self.m52.launcher_aim.get_mut(&fire_key(id, slot)) {
            aim.aimed_secs = 0.0;
            aim.engaged_until = 0;
        }
    }

    /// Seconds until the last of weapon `slot`'s soldiers on squad `id` has reloaded and aimed.
    pub(crate) fn launcher_cycle_left(&self, id: SquadId, slot: Option<usize>) -> f32 {
        let Some(sq) = self.squads.get(&id) else {
            return 0.0;
        };
        let squad_clock = match slot {
            Some(i) => sq.slot_weapons.get(i).map_or(0.0, |s| s.cooldown_secs),
            None => sq.shot_cooldown,
        };
        per_soldier_shooters(sq, slot)
            .and_then(|_| self.m52.fire.get(&fire_key(id, slot)))
            .map_or(squad_clock, |c| {
                c.cooldowns.iter().copied().fold(squad_clock, f32::max)
            })
    }

    /// Whether the slot weapon squad `id` fires at the ground is loaded. `true` for a squad
    /// that fires its own weapon there (the squad clock covers that one).
    pub(crate) fn ground_launcher_ready(&self, sq: &Squad) -> bool {
        let Some(i) = ground_slot(sq) else {
            return true;
        };
        let Some(sw) = sq.slot_weapons.get(i) else {
            return true;
        };
        match self.m52.fire.get(&fire_key(sq.id, Some(i))) {
            Some(c) if per_soldier_shooters(sq, Some(i)).is_some() => {
                c.cooldowns.is_empty() || c.cooldowns.iter().any(|&cd| cd <= GROUND_READY_SECS)
            }
            _ => sw.cooldown_secs <= GROUND_READY_SECS,
        }
    }

    /// The slot weapon squad `id` fires at the ground went off: one tube reloads for
    /// `cycle_secs`.
    pub(crate) fn ground_launcher_fired(&mut self, id: SquadId, cycle_secs: f32) {
        let tick = self.tick;
        let Some(sq) = self.squads.get(&id) else {
            return;
        };
        let Some(i) = ground_slot(sq) else {
            let own = sq.weapon.clone();
            self.launcher_fired(id, None, &own, cycle_secs);
            return;
        };
        let weapon = sq.slot_weapons[i].weapon.clone();
        let own_clocks = per_soldier_shooters(sq, Some(i)).is_some();
        // The slot's clock still ticks once in this step.
        let reload = tick_cycle(cycle_secs) + SIM_DT;
        let mut squad_clock = reload;
        if own_clocks && let Some(c) = self.m52.fire.get_mut(&fire_key(id, Some(i))) {
            if let Some(cd) = c.cooldowns.iter_mut().find(|cd| **cd <= GROUND_READY_SECS) {
                *cd = reload;
            }
            c.last_fire_tick = tick;
            squad_clock = self.m52_next_shot_secs(id, Some(i), u32::MAX);
        }
        if let Some(sw) = self
            .squads
            .get_mut(&id)
            .and_then(|s| s.slot_weapons.get_mut(i))
        {
            sw.cooldown_secs = squad_clock;
        }
        self.launcher_fired(id, Some(i), &weapon, cycle_secs);
    }

    /// How many of the launchers in `slot` of squad `id` are loaded; `None` when the weapon is
    /// no launcher or one soldier carries it (its clock is the slot's).
    pub(crate) fn launchers_loaded(&self, id: SquadId, slot: Option<usize>) -> Option<u32> {
        let sq = self.squads.get(&id)?;
        let w = slot.map_or(Some(&sq.weapon), |i| {
            sq.slot_weapons.get(i).map(|s| &s.weapon)
        })?;
        if !is_handheld_launcher(w) {
            return None;
        }
        per_soldier_shooters(sq, slot)?;
        let c = self.m52.fire.get(&fire_key(id, slot))?;
        Some(
            c.cooldowns
                .iter()
                .filter(|&&cd| cd <= FIRE_READY_EPS)
                .count() as u32,
        )
    }

    /// The loaded launchers in `slot` of squad `id` fired one volley at a structure; the squad
    /// clock holds the whole cycle. Each fired tube reloads, the others keep their clocks.
    pub(crate) fn launchers_fired_at_structure(&mut self, id: SquadId, slot: Option<usize>) {
        let Some(sq) = self.squads.get(&id) else {
            return;
        };
        let (weapon, cycle_secs) = match slot {
            Some(i) => match sq.slot_weapons.get(i) {
                Some(sw) => (sw.weapon.clone(), sw.cooldown_secs),
                None => return,
            },
            None => (sq.weapon.clone(), sq.shot_cooldown),
        };
        if !is_handheld_launcher(&weapon) {
            return;
        }
        if self.launchers_loaded(id, slot).is_some_and(|n| n > 0) {
            let tick = self.tick;
            if let Some(c) = self.m52.fire.get_mut(&fire_key(id, slot)) {
                for cd in c.cooldowns.iter_mut().filter(|cd| **cd <= FIRE_READY_EPS) {
                    *cd = tick_cycle(cycle_secs);
                }
                c.last_fire_tick = tick;
            }
            let next = self.m52_next_shot_secs(id, slot, u32::MAX);
            if let Some(sq) = self.squads.get_mut(&id) {
                match slot.and_then(|i| sq.slot_weapons.get_mut(i)) {
                    Some(sw) => sw.cooldown_secs = next,
                    None => sq.shot_cooldown = next,
                }
            }
        }
        self.launcher_fired(id, slot, &weapon, cycle_secs);
    }
}
