//! Every soldier fires on his own aim, burst, cooldown and reload clock.
//!
//! * **Every soldier fires on his own cycle (BUG-075).** A squad used to fire one volley
//!   from every living soldier at once on one squad-wide cooldown, so the whole squad
//!   cracked off in lockstep. Now each soldier who carries a squad weapon (rifle, SMG,
//!   or a slot weapon two or more of them carry) keeps his own aim, burst, cooldown and
//!   reload clock ([`ModelFireCycle`]). On a fresh engagement the soldiers open fire
//!   staggered across one cycle, and each cycle draws its own retail `min..max` spread
//!   ([`crate::stats::WeaponStats::cycle_jitter_secs`]), so the rhythms drift apart. The
//!   spread averages zero and each soldier keeps the squad's tick-rounded cycle as his
//!   mean, so the squad's fire rate and damage are unchanged. Each soldier's burst is its
//!   own [`crate::ShotEvent`] from where he stands (a garrison's from the house, which the
//!   window pass then moves to a window), and [`ShotShooter`] (in
//!   [`SimWorld::last_shot_shooters`]) names the squad and soldier behind it. The squad-wide
//!   clock still runs and shows the next soldier's; structure, ground and garrison fire use
//!   it, so the squad fires only when both are up.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use crate::{det_roll, SIM_DT, SimWorld, Squad, SquadId};
use crate::stats::WeaponStats;

/// A soldier whose clock is at or under this (s) is ready to fire.
pub const FIRE_READY_EPS: f32 = 1e-4;

/// The soldier behind one shot of [`SimWorld::last_shots`] this tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShotShooter {
    /// Index of the shot in [`SimWorld::last_shots`].
    pub shot_index: usize,
    pub squad_id: SquadId,
    /// Index into the squad's `model_hps` / `slot_offsets` of the soldier who fired.
    pub model_index: u32,
    /// The slot weapon he fired (index into `slot_weapons`), `None` for the squad weapon.
    pub slot: Option<u8>,
}

/// One squad weapon's per-soldier clocks (soldier `k` of the weapon's carriers).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelFireCycle {
    /// Seconds until each soldier fires again (at most one tick under zero).
    pub cooldowns: Vec<f32>,
    /// Rounds left in each soldier's clip.
    pub mags: Vec<u32>,
    /// Tick any of them last fired.
    pub last_fire_tick: u64,
    /// Bursts fired so far: salts each soldier's spread rolls.
    pub bursts: u32,
}

/// Milestone 52 bookkeeping.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct M52State {
    /// Per-soldier weapon clocks by [`fire_key`].
    #[serde(default)]
    pub fire: BTreeMap<u64, ModelFireCycle>,
    /// Hand-held AT launchers being aimed, by [`fire_key`] ([`crate::combat::handheld_at`]).
    #[serde(default)]
    pub launcher_aim: BTreeMap<u64, crate::combat::handheld_at::LauncherAim>,
    /// Lane D (BUG-081): the blast being resolved right now lays this weapon's retail
    /// `area_effect.suppression` bands through its cover table
    /// ([`crate::combat::suppression::blast_suppression_at`]). Set only around one blast.
    #[serde(skip)]
    pub(crate) blast_suppression: Option<Box<WeaponStats>>,
}

/// Key of a squad weapon's clocks: the squad, and `0` for its own weapon or `1 + slot`.
pub fn fire_key(id: SquadId, slot: Option<usize>) -> u64 {
    u64::from(id) << 8 | slot.map_or(0, |s| (s as u64 + 1).min(255))
}

/// The soldiers who fire weapon `slot` of `sq` on their own clocks: `(first model index,
/// count)`. Slot-weapon carriers come first in model order, then the squad-weapon soldiers.
/// `None` for everything that fires as one gun: vehicles, team weapons, sniper teams, cannons,
/// mortars and a weapon only one soldier carries.
pub fn per_soldier_shooters(sq: &Squad, slot: Option<usize>) -> Option<(u32, u32)> {
    if !sq.role.is_infantry() || sq.role.is_team_weapon() || sq.is_true_sniper() {
        return None;
    }
    let (first, count, weapon) = match slot {
        None => {
            let carriers: u32 = sq.slot_weapons.iter().map(|s| s.carriers).sum();
            (
                carriers.min(sq.models),
                sq.models.saturating_sub(carriers),
                &sq.weapon,
            )
        }
        Some(i) => {
            let sw = sq.slot_weapons.get(i)?;
            let before: u32 = sq.slot_weapons.iter().take(i).map(|s| s.carriers).sum();
            let first = before.min(sq.models);
            (
                first,
                sw.carriers.min(sq.models.saturating_sub(first)),
                &sw.weapon,
            )
        }
    };
    (count >= 2 && !weapon.is_cannon && !weapon.is_mortar).then_some((first, count))
}

/// A cycle rounded up to whole ticks, as the squad-wide cooldown always ran it.
pub fn tick_cycle(secs: f32) -> f32 {
    ((secs / SIM_DT) - 1e-4).ceil().max(1.0) * SIM_DT
}

/// The clocks of `cycle` for `count` soldiers, grown or cut to that many. New soldiers
/// (reinforcements) join staggered across one cycle of `mean` seconds.
fn fit(cycle: &mut ModelFireCycle, count: usize, mag: u32, mean: f32, tick: u64, id: SquadId) {
    while cycle.cooldowns.len() < count {
        let k = cycle.cooldowns.len() as u32;
        let u = det_roll(tick, id, 0x52f0 + k);
        cycle.cooldowns.push(if cycle.last_fire_tick == 0 {
            0.0
        } else {
            u * mean
        });
        cycle.mags.push(mag.max(1));
    }
    cycle.cooldowns.truncate(count);
    cycle.mags.truncate(count);
}

impl M52State {
    /// Soldier `gone` of `sq` has fallen: his clock on weapon `slot` goes, the others keep
    /// theirs. When a man with a slot weapon falls, the first man behind takes it up and leaves
    /// the clocks of the squad's own weapon.
    pub(crate) fn drop_soldier(&mut self, sq: &Squad, slot: Option<usize>, gone: u32) {
        let Some(cycle) = self.fire.get_mut(&fire_key(sq.id, slot)) else {
            return;
        };
        let carriers = |n: usize| sq.slot_weapons.iter().take(n).map(|s| s.carriers).sum::<u32>();
        let first = carriers(slot.unwrap_or(sq.slot_weapons.len()));
        let at = match gone.checked_sub(first) {
            Some(k) => k as usize,
            // The weapon is gone with him if fewer men carry one than the clocks tell.
            None if cycle.cooldowns.len() > sq.models.saturating_sub(first) as usize => 0,
            None => return,
        };
        if at < cycle.cooldowns.len() {
            cycle.cooldowns.remove(at);
            cycle.mags.remove(at);
        }
    }
}

impl SimWorld {
    /// Advance one tick of weapon `slot`'s per-soldier clocks on squad `id` and say whether
    /// any of its soldiers is ready. `None` when the weapon fires as one gun.
    pub(crate) fn m52_tick_clocks(&mut self, id: SquadId, slot: Option<usize>) -> Option<bool> {
        let sq = self.squads.get(&id)?;
        let (_, count) = per_soldier_shooters(sq, slot)?;
        let mag = match slot {
            None => sq.weapon.mag_size,
            Some(i) => sq.slot_weapons.get(i).map_or(1, |s| s.weapon.mag_size),
        };
        let cycle = self.m52.fire.entry(fire_key(id, slot)).or_default();
        fit(cycle, count as usize, mag, 0.0, self.tick, id);
        let mut ready = false;
        for cd in &mut cycle.cooldowns {
            // A soldier kept from firing (no target, turning) banks at most one tick.
            *cd = (*cd - SIM_DT).max(-SIM_DT);
            ready |= *cd <= FIRE_READY_EPS;
        }
        Some(ready)
    }

    /// The soldiers of weapon `slot` on squad `id` who fire this tick, as model indices,
    /// with their clocks restarted: each takes his own shot or reload cycle (`shot_secs`,
    /// `reload_secs`, already tick-rounded means) plus his retail spread. On a fresh
    /// engagement (nobody fired for over a cycle) the ready soldiers open up staggered
    /// across one cycle, the first at once. Also returns each firing soldier's rounds left
    /// before he fired (the last one reloads).
    ///
    /// Only the first `ports` soldiers fire (a garrison's windows, `u32::MAX` elsewhere). The
    /// others stand ready over the cycle after the next shot, so that they do not all fire
    /// at once when the squad gets a wall with more windows.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn m52_take_volley(
        &mut self,
        id: SquadId,
        slot: Option<usize>,
        weapon: &WeaponStats,
        dist: f32,
        moving: bool,
        vet_cd_mult: f32,
        vet_reload_mult: f32,
        shot_secs: f32,
        reload_secs: f32,
        ports: u32,
    ) -> Vec<(u32, u32)> {
        let Some((first, count)) = self
            .squads
            .get(&id)
            .and_then(|sq| per_soldier_shooters(sq, slot))
        else {
            return Vec::new();
        };
        let tick = self.tick;
        let mag_size = weapon.mag_size.max(1);
        let cycle = self.m52.fire.entry(fire_key(id, slot)).or_default();
        fit(cycle, count as usize, mag_size, shot_secs, tick, id);
        let firing = count.min(ports) as usize;
        let fresh = cycle.last_fire_tick == 0
            || tick.saturating_sub(cycle.last_fire_tick) as f32 * SIM_DT
                > shot_secs.max(reload_secs) + 2.0 * SIM_DT;
        let ready: Vec<usize> = (0..firing)
            .filter(|&k| cycle.cooldowns[k] <= FIRE_READY_EPS)
            .collect();
        let mut out = Vec::new();
        if fresh {
            // Stagger: the first ready soldier fires now, the rest spread over the cycle.
            let n = ready.len().max(1) as f32;
            for (j, &k) in ready.iter().enumerate() {
                if j == 0 {
                    continue;
                }
                let u = det_roll(
                    tick,
                    id,
                    0x52a0 + k as u32 + slot.map_or(0, |s| 16 * (s as u32 + 1)),
                );
                cycle.cooldowns[k] = (j as f32 + u) / n * shot_secs;
            }
        }
        for k in 0..firing {
            if cycle.cooldowns[k] > FIRE_READY_EPS {
                continue;
            }
            let rounds = cycle.mags[k].max(1);
            let reload = rounds <= 1;
            let salt = cycle
                .bursts
                .wrapping_mul(97)
                .wrapping_add(k as u32 * 7 + slot.map_or(0, |s| 1 + s as u32) * 131);
            let u = [
                det_roll(tick, id, 0x5200 ^ salt),
                det_roll(tick, id, 0x5300 ^ salt),
                det_roll(tick, id, 0x5400 ^ salt),
            ];
            let mean = if reload { reload_secs } else { shot_secs };
            let jitter = weapon
                .cycle_jitter_secs(dist, moving, vet_cd_mult, vet_reload_mult, reload, u)
                .clamp(-0.45 * mean, 0.45 * mean);
            cycle.cooldowns[k] += (mean + jitter).max(SIM_DT);
            cycle.mags[k] = if reload { mag_size } else { rounds - 1 };
            cycle.bursts = cycle.bursts.wrapping_add(1);
            out.push((first + k as u32, rounds));
        }
        if !out.is_empty() {
            cycle.last_fire_tick = tick;
        }
        let (at_windows, waiting) = cycle.cooldowns.split_at_mut(firing);
        let next = at_windows.iter().copied().fold(f32::INFINITY, f32::min);
        if next.is_finite() {
            for (k, cd) in waiting.iter_mut().enumerate() {
                *cd = next.max(0.0) + det_roll(tick, id, 0x5500 + k as u32) * shot_secs;
            }
        }
        out
    }

    /// Seconds until the next of the first `ports` soldiers of weapon `slot` on `id` fires
    /// (the squad-wide `shot_cooldown` readers keep a meaning).
    pub(crate) fn m52_next_shot_secs(&self, id: SquadId, slot: Option<usize>, ports: u32) -> f32 {
        self.m52
            .fire
            .get(&fire_key(id, slot))
            .and_then(|c| c.cooldowns.iter().copied().take(ports as usize).reduce(f32::min))
            .unwrap_or(0.0)
            .max(0.0)
    }

    /// Drop the clocks of squads that are gone.
    pub(crate) fn m52_prune(&mut self) {
        let squads = &self.squads;
        let alive = |k: &u64| {
            squads
                .get(&((k >> 8) as SquadId))
                .is_some_and(|s| s.models > 0)
        };
        self.m52.fire.retain(|k, _| alive(k));
        self.m52.launcher_aim.retain(|k, _| alive(k));
    }

    pub(crate) fn m52_hash_words(&self) -> Vec<u64> {
        let mut out = Vec::new();
        for (k, c) in &self.m52.fire {
            out.push(*k);
            out.push(c.last_fire_tick ^ u64::from(c.bursts) << 40);
            for (cd, m) in c.cooldowns.iter().zip(&c.mags) {
                out.push(u64::from(cd.to_bits()) | u64::from(*m) << 32);
            }
        }
        for (k, a) in &self.m52.launcher_aim {
            out.push(*k);
            out.push(u64::from(a.aimed_secs.to_bits()));
            out.push(a.last_aim_tick ^ a.engaged_until << 32);
        }
        out
    }
}
