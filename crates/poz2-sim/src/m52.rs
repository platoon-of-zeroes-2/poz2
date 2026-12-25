//! Milestone 52: JD's playtest fixes (BUG-071..079), the simulation side.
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
//! * **No direct fire into the fog (BUG-075 audit).** Base bunkers, the OKW HQ flak and the
//!   field emplacements that pick their own targets (MG bunker, mortar pit, Pak 43, Bofors,
//!   17-pounder, flak emplacement) only checked sight against camouflaged targets: they
//!   fired at anything in range, seen or not. They now need the target revealed to their
//!   team, like every squad, team weapon and vehicle already did. An attack order on a
//!   squad that slips into the fog walks to its last-known spot instead of tracking it
//!   blind; attack-ground and barrages still fire into the fog on purpose.
//! * **Wire is built from beside each segment (BUG-073).** A squad on one segment of a
//!   dragged wire, sandbag or tank-trap line used to count as "there" anywhere within 3 m
//!   of the segment's rim, so it stayed by the previous segment and stretched its men up
//!   to 6 m out, and a man brushing over his marker while walking added progress. It now
//!   walks to each segment's own stand spot ([`LINE_STAND_REACH_M`]) and works only once
//!   it holds there ([`SimWorld::m52_line_builder_settled`]).
//! * **Cover seats hold (BUG-077).** The AI re-ordered squads that already held cover
//!   onto their own spot with a facing every time it thought, and each such order
//!   re-solved the squad's formation, so the men walked between seats mid-fight. The AI
//!   now leaves a squad in cover alone, a move onto the spot a settled squad already
//!   holds keeps its seats ([`SimWorld::m52_hold_seats`]), and when separation or a
//!   structure push nudges an idle squad's centre its men stay where they stand
//!   ([`keep_men_in_place`]).
//! * **Retail sandbag walls (BUG-079).** Each wall is as long and as deep as the simbox
//!   of the blueprint it stands for ([`retail_sandbag_half_extents`]): the German,
//!   OKW and British fence piece 4.92 m by 1.44 m, the Soviet and US wall 9.6 m by 1.8 m,
//!   and the heavy cover it lays runs the whole wall instead of a 2.8 m disc.
//!
//! Retail values read from the live `AttribArchive.sga` (patch 4.0.24336.0): see the
//! constants below and `docs/bug-log.md` BUG-071..079.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::protocol::{FieldDefense, FieldDefenseKind};
use crate::stats::WeaponStats;
use crate::{
    CoverLevel, SIM_DT, SimWorld, Squad, SquadId, SquadRole, det_roll, dist_sq, wrap_angle,
};

/// A soldier whose clock is at or under this (s) is ready to fire.
pub const FIRE_READY_EPS: f32 = 1e-4;

/// Retail German, OKW and British sandbag fence simbox half extents (m):
/// `german_sandbag_fence__construction__`, `german_sandbag_fence_cmd__construction__mp`,
/// `wg_sandbag_fence__construction__mp`, `truppen_sandbag_fence__construction__` and
/// `brit_sandbag_fence_sapper__construction__` `entity_blueprint_ext/simbox/scale`
/// `x 2.46, y 1.00284, z 0.72243` (offset `x -0.04, z -0.09171`), placement `tp_fence`.
/// The fence mesh (`infantry_sandbag_fence.rgm`, `sandbag_fence.rgm`) is 5.70 m long and
/// 1.445 m deep, so the simbox is a half extent.
pub const FENCE_SANDBAG_HALF_LEN_M: f32 = 2.46;
pub const FENCE_SANDBAG_HALF_DEPTH_M: f32 = 0.722_43;
pub const FENCE_SANDBAG_HALF_HEIGHT_M: f32 = 1.002_84;
/// Retail Soviet and US Forces sandbag wall simbox half extents (m):
/// `sand_bag_soviet__construction__mp` and `aef_sandbagwall_cover_specialization__construction__`
/// `x 4.8, y 0.45, z 0.9` (offset `x -0.07, z -0.06`), placement `tp_structure`; mesh
/// `sandbag_dirtwall_long_01.rgm`.
pub const WALL_SANDBAG_HALF_LEN_M: f32 = 4.8;
pub const WALL_SANDBAG_HALF_DEPTH_M: f32 = 0.9;
pub const WALL_SANDBAG_HALF_HEIGHT_M: f32 = 0.45;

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
    /// Lane D (BUG-081): the blast being resolved right now lays this weapon's retail
    /// `area_effect.suppression` bands through its cover table
    /// ([`crate::m52_suppression::blast_suppression_at`]). Set only around one blast.
    #[serde(skip)]
    pub(crate) blast_suppression: Option<Box<WeaponStats>>,
}

/// Key of a squad weapon's clocks: the squad, and `0` for its own weapon or `1 + slot`.
pub fn fire_key(id: SquadId, slot: Option<usize>) -> u64 {
    u64::from(id) << 8 | slot.map_or(0, |s| (s as u64 + 1).min(255))
}

/// The soldiers who fire weapon `slot` of `sq` on their own clocks: `(first model index,
/// count)`. Slot-weapon carriers come first in model order, then the squad-weapon soldiers.
/// `None` for everything that fires as one gun: vehicles, team weapons, snipers, cannons,
/// mortars and a weapon only one soldier carries.
pub fn per_soldier_shooters(sq: &Squad, slot: Option<usize>) -> Option<(u32, u32)> {
    if !sq.role.is_infantry() || sq.role.is_team_weapon() || sq.role == SquadRole::Sniper {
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
        let fresh = cycle.last_fire_tick == 0
            || tick.saturating_sub(cycle.last_fire_tick) as f32 * SIM_DT
                > shot_secs.max(reload_secs) + 2.0 * SIM_DT;
        let ready: Vec<usize> = (0..count as usize)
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
        for k in 0..count as usize {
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
        out
    }

    /// Seconds until the next soldier of weapon `slot` on `id` fires (the squad-wide
    /// `shot_cooldown` readers keep a meaning).
    pub(crate) fn m52_next_shot_secs(&self, id: SquadId, slot: Option<usize>) -> f32 {
        self.m52
            .fire
            .get(&fire_key(id, slot))
            .and_then(|c| c.cooldowns.iter().copied().reduce(f32::min))
            .unwrap_or(0.0)
            .max(0.0)
    }

    /// Drop the clocks of squads that are gone.
    pub(crate) fn m52_prune(&mut self) {
        let squads = &self.squads;
        self.m52.fire.retain(|k, _| {
            squads
                .get(&((k >> 8) as SquadId))
                .is_some_and(|s| s.models > 0)
        });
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
        out
    }

    /// A move order onto the spot squad `id` already holds: an idle infantry squad settled
    /// in cover keeps its seats (only a facing that turns it to the far side of the cover
    /// re-seats it). Returns `true` when the order is spent on that.
    pub(crate) fn m52_hold_seats(
        &mut self,
        id: SquadId,
        x: f32,
        z: f32,
        facing: Option<f32>,
    ) -> bool {
        // BUG-642 (M87): its gun was shoved aside there, clear of a building's wall.
        let beside = self
            .squads
            .get(&id)
            .is_some_and(|sq| self.m87_gun_waits_beside(sq, (x, z), facing));
        let Some(sq) = self.squads.get_mut(&id) else {
            return false;
        };
        let (x, z) = if beside { (sq.x, sq.z) } else { (x, z) };
        if crate::m85_gait::crew_stays_put(sq, (x, z), facing) {
            return true;
        }
        let settled = !sq.role.is_vehicle()
            && !crate::is_crewed_weapon(sq.role)
            && sq.target_pos.is_none()
            && sq.waypoints.is_empty()
            && !sq.retreating
            && sq.garrisoned_in.is_none()
            && sq.boarded_in.is_none()
            && sq.cover != CoverLevel::Open
            && sq.models > 0;
        if !settled || dist_sq(sq.x, sq.z, x, z) > HOLD_SEATS_RADIUS_M * HOLD_SEATS_RADIUS_M {
            return false;
        }
        let held_face = sq
            .cover_facing
            .or(sq.desired_facing)
            .unwrap_or(sq.facing_yaw);
        if facing.is_some_and(|f| wrap_angle(f - held_face).abs() > std::f32::consts::FRAC_PI_2) {
            return false;
        }
        sq.capturing_point = None;
        sq.order = crate::OrderKind::None;
        sq.focus_target = None;
        sq.focus_building = None;
        if sq.cover_facing.is_none()
            && let Some(f) = facing
        {
            sq.desired_facing = Some(f);
        }
        true
    }

    /// Whether `site` is one segment of a dragged defense line.
    pub(crate) fn m52_line_site(&self, site: crate::m27_markers::WorkSite) -> bool {
        let crate::m27_markers::WorkSite::Defense(did) = site else {
            return false;
        };
        self.field_defenses.iter().any(|d| {
            d.id == did
                && matches!(
                    d.kind,
                    FieldDefenseKind::BarbedWire
                        | FieldDefenseKind::Sandbags
                        | FieldDefenseKind::TankTrap
                )
        })
    }

    /// BUG-073: a squad on a line segment works only once it holds beside that segment
    /// (no walk order left). A man brushing over his marker on the way past no longer
    /// adds progress from metres away.
    pub(crate) fn m52_line_builder_settled(&self, sid: SquadId, did: u32) -> bool {
        if !self.m52_line_site(crate::m27_markers::WorkSite::Defense(did)) {
            return true;
        }
        self.squads
            .get(&sid)
            .is_some_and(|sq| sq.target_pos.is_none() && sq.waypoints.is_empty())
    }

    /// Retail half extents `(length, depth)` of sandbag wall `d`: the simbox of the
    /// blueprint it stands for (Conscript walls are the Soviet wall).
    pub fn retail_sandbag_half_extents(&self, d: &FieldDefense) -> (f32, f32) {
        if self.sandbag_is_conscript_wall(d.id) {
            return (WALL_SANDBAG_HALF_LEN_M, WALL_SANDBAG_HALF_DEPTH_M);
        }
        let ebp = self.defense_marker_ebp(d);
        match self.stats.build_markers.get(&ebp) {
            Some(set) if set.half_x > 0.5 && set.half_z > 0.1 => {
                let (len, depth) = if set.half_x >= set.half_z {
                    (set.half_x, set.half_z)
                } else {
                    (set.half_z, set.half_x)
                };
                (len, depth)
            }
            _ => sandbag_half_extents_for(&ebp),
        }
    }
}

/// Offline half extents `(length, depth)` of a sandbag blueprint (see the constants).
pub fn sandbag_half_extents_for(ebp: &str) -> (f32, f32) {
    if ebp.starts_with("sand_bag_soviet") || ebp.starts_with("aef_sandbagwall") {
        (WALL_SANDBAG_HALF_LEN_M, WALL_SANDBAG_HALF_DEPTH_M)
    } else {
        (FENCE_SANDBAG_HALF_LEN_M, FENCE_SANDBAG_HALF_DEPTH_M)
    }
}

/// How far (m) past a sandbag wall's face its heavy cover strip reaches: the men hug the
/// face [`crate::COVER_HUG_GAP_M`] out and a second rank kneels
/// [`crate::COVER_SECOND_RANK_M`] behind them.
pub const SANDBAG_COVER_REACH_M: f32 = 1.8;

/// A squad working a line segment (wire, sandbags, tank trap) holds once its centre is
/// this close (m) to the segment's stand spot, beside the segment.
pub const LINE_STAND_REACH_M: f32 = 1.25;

/// A move order lands within this (m) of an idle squad's centre counts as "stay here".
pub const HOLD_SEATS_RADIUS_M: f32 = 1.0;

/// Move squad `sq`'s centre to `(nx, nz)` without moving its men: separation and structure
/// push-outs shift the centre, and the men used to slide with it and then walk back to their
/// cover seats, tick after tick. The seats of a standing squad stay where they are as well.
///
/// Milestone 85: the men of a marching squad keep their ground too and walk after it. Royal
/// Engineers ordered away from the bunker they had just raised jumped 3.7 m out of it with
/// their centre in one tick.
pub fn keep_men_in_place(sq: &mut Squad, nx: f32, nz: f32) {
    let (dx, dz) = (nx - sq.x, nz - sq.z);
    if !sq.role.is_vehicle() && (dx != 0.0 || dz != 0.0) {
        let seats: &mut [(f32, f32)] = if sq.target_pos.is_none() {
            &mut sq.slot_goal_offsets
        } else {
            &mut []
        };
        for o in sq.slot_offsets.iter_mut().chain(seats) {
            o.0 -= dx;
            o.1 -= dz;
        }
    }
    sq.x = nx;
    sq.z = nz;
}

/// Whether `kind` is a sandbag wall.
pub fn is_sandbag(kind: FieldDefenseKind) -> bool {
    kind == FieldDefenseKind::Sandbags
}
