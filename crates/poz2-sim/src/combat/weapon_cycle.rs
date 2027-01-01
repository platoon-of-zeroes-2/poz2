//! A weapon file's own fire cycle: aim, wind-up, burst, cooldown, reload and the DPS they give.
//!
//! * **Mortar cadence.** Mortars fire on the full retail shell cycle
//!   ([`crate::stats::WeaponStats::mortar_shot_cycle_secs`], 10-12 s a shell), not the
//!   bare reload floored at 2.5 s.
//! * **Fire-rate audit.** [`RetailWeaponCycle`] reads every timing field of a weapon file on
//!   its own (aim ready / fire time and range curve, wind up and down, burst duration, rate
//!   of fire and their range curves, moving burst and cooldown multipliers, cooldown and
//!   reload with their range curves, reload frequency). [`RetailWeaponCycle::cyclic_dps`] is
//!   the retail clip formula; [`fielded_cyclic_dps`] the same formula on a loaded
//!   [`WeaponStats`]. The 163-squad gate in `weapon_cycle_and_barrage_tests` holds both to zero drift at
//!   the near, mid and far bands of every primary, secondary and slot weapon.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_rgd::{RgdTable, RgdValue};
use poz2_vfs::Vfs;
use serde::{Deserialize, Serialize};
use crate::stats::{fixup_distance_breakpoints, read_rgd, WeaponStats};

/// A retail `near / mid / far` triple.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Nmf {
    pub near: f32,
    pub mid: f32,
    pub far: f32,
}

impl Default for Nmf {
    fn default() -> Self {
        Self::splat(1.0)
    }
}

impl Nmf {
    pub const fn splat(v: f32) -> Self {
        Self {
            near: v,
            mid: v,
            far: v,
        }
    }

    pub(crate) fn read(t: Option<&RgdTable>, default: f32) -> Self {
        let g = |k: &str| {
            t.and_then(|t| t.get(k))
                .and_then(RgdValue::as_f32)
                .unwrap_or(default)
        };
        Self {
            near: g("near"),
            mid: g("mid"),
            far: g("far"),
        }
    }

    /// The band's value: `0` near, `1` mid, `2` far.
    pub fn band(&self, band: usize) -> f32 {
        match band {
            0 => self.near,
            1 => self.mid,
            _ => self.far,
        }
    }
}

/// The retail weapon timing and damage fields of one `attrib/weapon/**.rgd`, read with no
/// help from the sim's loader (no fallbacks, no clamps).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct RetailWeaponCycle {
    pub stem: String,
    pub damage: f32,
    pub accuracy: Nmf,
    pub penetration: Nmf,
    /// `range.distance` after the retail fixups (`far < near` -> `near`, `mid -1` -> halfway).
    pub band_distance: Nmf,
    pub range_max: f32,
    /// `aim.ready_aim_time` (min + max) / 2: once, when a new target is taken.
    pub ready_aim: f32,
    /// `aim.fire_aim_time` (min + max) / 2: before every shot or burst.
    pub fire_aim: f32,
    pub aim_mult: Nmf,
    pub wind_up: f32,
    pub wind_down: f32,
    pub can_burst: bool,
    pub burst_duration: f32,
    pub burst_duration_mult: Nmf,
    pub burst_rate_of_fire: f32,
    pub burst_rate_of_fire_mult: Nmf,
    pub moving_burst_mult: f32,
    pub cooldown: f32,
    pub cooldown_mult: Nmf,
    pub moving_cooldown_mult: f32,
    pub moving_accuracy_mult: f32,
    /// `reload.frequency` (min + max) / 2: cooldowns between reloads.
    pub reload_frequency: f32,
    pub reload_duration: f32,
    pub reload_mult: Nmf,
    pub deflection_damage_multiplier: f32,
}

/// Share of its damage a round of `weapon_bag` still deals when the plate stops it:
/// `deflection/deflection_damage_multiplier`, or nothing where `deflection/has_deflection_damage`
/// is off. `None` when the file has no `deflection` block.
///
/// Both readers looked for the two fields at the root of the bag, where no weapon has them, so
/// a Panzerschreck, a bazooka or a Brummbär's shell that bounced did nothing at all.
pub(crate) fn deflection_share(wb: &RgdTable) -> Option<f32> {
    let t = wb.get("deflection").and_then(RgdValue::as_table)?;
    if !t.get("has_deflection_damage").and_then(RgdValue::as_bool)? {
        return Some(0.0);
    }
    Some(t.get("deflection_damage_multiplier").and_then(RgdValue::as_f32)?.max(0.0))
}

fn avg_min_max(t: Option<&RgdTable>) -> Option<f32> {
    let t = t?;
    let mn = t.get("min").and_then(RgdValue::as_f32);
    let mx = t.get("max").and_then(RgdValue::as_f32);
    match (mn, mx) {
        (Some(a), Some(b)) => Some((a + b) * 0.5),
        (Some(a), None) | (None, Some(a)) => Some(a),
        _ => None,
    }
}

impl RetailWeaponCycle {
    /// Decode `weapon_bag` of the weapon file at `path`.
    pub fn from_weapon_bag(stem: &str, wb: &RgdTable) -> Self {
        let tab = |p: &[&str]| wb.get_path(p).and_then(RgdValue::as_table);
        let num = |p: &[&str]| wb.get_path(p).and_then(RgdValue::as_f32);
        let (dmn, dmx) = (
            num(&["damage", "min"]).unwrap_or(0.0),
            num(&["damage", "max"]).unwrap_or(0.0),
        );
        let damage = if dmn > 0.0 && dmx > 0.0 {
            (dmn + dmx) * 0.5
        } else {
            dmn.max(dmx)
        };
        let range_max = num(&["range", "max"]).unwrap_or(0.0);
        let near = num(&["range", "distance", "near"]).unwrap_or(-1.0);
        let mid = num(&["range", "distance", "mid"]).unwrap_or(-1.0);
        let far = num(&["range", "distance", "far"]).unwrap_or(-1.0);
        let far = if far > 0.0 {
            far.min(range_max.max(far))
        } else {
            range_max
        };
        let (n, m, f) = fixup_distance_breakpoints(near.max(0.0), mid, far);
        let can_burst = wb
            .get_path(&["burst", "can_burst"])
            .and_then(RgdValue::as_bool)
            .unwrap_or(false);
        Self {
            stem: stem.to_ascii_lowercase(),
            damage,
            accuracy: Nmf::read(tab(&["accuracy"]), 0.0),
            penetration: Nmf::read(tab(&["penetration"]), 0.0),
            band_distance: Nmf {
                near: n,
                mid: m,
                far: f,
            },
            range_max,
            ready_aim: avg_min_max(tab(&["aim", "ready_aim_time"])).unwrap_or(0.0),
            fire_aim: avg_min_max(tab(&["aim", "fire_aim_time"])).unwrap_or(0.0),
            aim_mult: Nmf::read(tab(&["aim", "aim_time_multiplier"]), 1.0),
            wind_up: num(&["fire", "wind_up"]).unwrap_or(0.0),
            wind_down: num(&["fire", "wind_down"]).unwrap_or(0.0),
            can_burst,
            burst_duration: if can_burst {
                avg_min_max(tab(&["burst", "duration"])).unwrap_or(0.0)
            } else {
                0.0
            },
            burst_duration_mult: if can_burst {
                Nmf::read(tab(&["burst", "duration_multiplier"]), 1.0)
            } else {
                Nmf::default()
            },
            burst_rate_of_fire: if can_burst {
                avg_min_max(tab(&["burst", "rate_of_fire"])).unwrap_or(0.0)
            } else {
                0.0
            },
            burst_rate_of_fire_mult: if can_burst {
                Nmf::read(tab(&["burst", "rate_of_fire_multiplier"]), 1.0)
            } else {
                Nmf::default()
            },
            moving_burst_mult: num(&["moving", "burst_multiplier"]).unwrap_or(1.0),
            cooldown: avg_min_max(tab(&["cooldown", "duration"])).unwrap_or(0.0),
            cooldown_mult: Nmf::read(tab(&["cooldown", "duration_multiplier"]), 1.0),
            moving_cooldown_mult: num(&["moving", "cooldown_multiplier"]).unwrap_or(1.0),
            moving_accuracy_mult: num(&["moving", "accuracy_multiplier"]).unwrap_or(1.0),
            reload_frequency: avg_min_max(tab(&["reload", "frequency"])).unwrap_or(0.0),
            reload_duration: avg_min_max(tab(&["reload", "duration"])).unwrap_or(0.0),
            reload_mult: Nmf::read(tab(&["reload", "duration_multiplier"]), 1.0),
            deflection_damage_multiplier: deflection_share(wb).unwrap_or(0.0),
        }
    }

    /// Read the weapon file at `path` (`attrib/weapon/**/<stem>.rgd`).
    pub fn decode(vfs: &Vfs, path: &str) -> Option<Self> {
        let rgd = read_rgd(vfs, path)?;
        let wb = rgd.root.get("weapon_bag").and_then(RgdValue::as_table)?;
        let stem = path.rsplit('/').next()?.trim_end_matches(".rgd");
        Some(Self::from_weapon_bag(stem, wb))
    }

    /// Shots fired per clip: `reload.frequency + 1` (frequency is the cooldowns between
    /// reloads; `0` reloads after every shot).
    pub fn shots_per_clip(&self) -> u32 {
        self.reload_frequency.max(0.0).round() as u32 + 1
    }

    /// Rounds one burst fires at `band` (fractional, the retail average):
    /// `duration * duration_mult * rate_of_fire * rate_of_fire_mult`, at least one.
    pub fn rounds_per_burst(&self, band: usize) -> f32 {
        if !self.can_burst {
            return 1.0;
        }
        (self.burst_duration
            * self.burst_duration_mult.band(band)
            * self.burst_rate_of_fire
            * self.burst_rate_of_fire_mult.band(band))
        .max(1.0)
    }

    fn fire_secs(&self, band: usize) -> f32 {
        let burst = if self.can_burst {
            self.burst_duration * self.burst_duration_mult.band(band)
        } else {
            0.0
        };
        self.fire_aim * self.aim_mult.band(band) + self.wind_up + burst + self.wind_down
    }

    /// Seconds from the end of one shot or burst to the end of the next, without a reload.
    pub fn shot_cycle_secs(&self, band: usize) -> f32 {
        self.fire_secs(band) + self.cooldown * self.cooldown_mult.band(band)
    }

    /// The shot that empties the clip: the reload replaces the cooldown.
    pub fn reload_cycle_secs(&self, band: usize) -> f32 {
        self.fire_secs(band) + self.reload_duration * self.reload_mult.band(band)
    }

    /// Mean seconds a barrage gun rests between two shots: the cooldown, or the reload that
    /// takes its place after the last shot of a clip.
    pub fn mean_rest_secs(&self) -> f32 {
        if self.reload_duration <= 0.0 {
            return self.cooldown;
        }
        let clip = self.shots_per_clip() as f32;
        (self.cooldown * (clip - 1.0) + self.reload_duration) / clip
    }

    /// Seconds one clip takes: `(shots - 1)` shot cycles and one reload cycle.
    pub fn clip_secs(&self, band: usize) -> f32 {
        (self.shots_per_clip() - 1) as f32 * self.shot_cycle_secs(band)
            + self.reload_cycle_secs(band)
    }

    /// Retail effective cyclic DPS of one gun against a target of size 1 standing still in
    /// the open, at `band` (`0` near, `1` mid, `2` far):
    /// `damage * accuracy * rounds_per_burst * shots_per_clip / clip_secs`.
    pub fn cyclic_dps(&self, band: usize) -> f32 {
        let clip = self.clip_secs(band);
        if clip <= 1e-4 {
            return 0.0;
        }
        self.damage
            * self.accuracy.band(band)
            * self.rounds_per_burst(band)
            * self.shots_per_clip() as f32
            / clip
    }
}

/// Fielded distance of `band` on a loaded weapon: `range_near`, `range_mid`, or the far
/// accuracy band.
pub fn fielded_band_distance(w: &WeaponStats, band: usize) -> f32 {
    match band {
        0 => w.range_near,
        1 => w.range_mid,
        _ => w.far_breakpoint(),
    }
}

/// [`RetailWeaponCycle::cyclic_dps`] on a loaded weapon at `dist` m, standing still,
/// without veterancy: what one gun of the sim deals over a full clip.
pub fn fielded_cyclic_dps(w: &WeaponStats, dist: f32) -> f32 {
    cyclic_dps_at(w, dist, false)
}

fn cyclic_dps_at(w: &WeaponStats, dist: f32, moving: bool) -> f32 {
    let mag = w.mag_size.max(1) as f32;
    let clip = (mag - 1.0) * w.effective_shot_cycle_secs(dist, moving, 1.0)
        + w.effective_reload_cycle_secs(dist, 1.0);
    if clip <= 1e-4 {
        return 0.0;
    }
    w.damage * w.interp_accuracy(dist) * w.burst_rounds_exact(dist, moving) * mag / clip
}

/// PT-28: [`fielded_cyclic_dps`] against a target of `size` behind `armor`: what the hit
/// chance and the plate leave of it, by the rules a shot in the sim is rolled with.
///
/// A round with less than [`crate::PENETRATION_MIN_RATIO`] of the plate it hits never goes
/// through, however lucky. The Shock Troops' PPSh-41 (penetration 1) does nothing at all to a
/// Panzer IV (armor 180): the encyclopedia divided the two and promised 0.7 a second.
pub fn fielded_dps_against(w: &WeaponStats, dist: f32, size: f32, armor: f32) -> f32 {
    dps_against_at(w, dist, size, armor, false)
}

/// [`fielded_dps_against`] from a gunner on the move: with the weapon's own accuracy, burst and
/// cooldown there, and nothing from one that only fires at a halt.
pub fn fielded_dps_on_the_move(w: &WeaponStats, dist: f32, size: f32, armor: f32) -> f32 {
    dps_against_at(w, dist, size, armor, true)
}

fn dps_against_at(w: &WeaponStats, dist: f32, size: f32, armor: f32, moving: bool) -> f32 {
    let accuracy = w.interp_accuracy(dist);
    if w.is_mortar || dist > w.range_far + 0.01 || accuracy <= 0.0 || (moving && w.disable_moving_firing) {
        return 0.0;
    }
    let size = size * if moving { w.moving_acc_mult } else { 1.0 };
    let hits = (accuracy * size).min(1.0) / accuracy;
    let through = crate::penetration_ratio(w.interp_penetration(dist), armor);
    let bounced = crate::deflection_chip_damage(1.0, w.deflection_damage_multiplier).min(1.0);
    let dps = cyclic_dps_at(w, dist, moving) * hits * (through + (1.0 - through) * bounced);
    if dps.is_finite() { dps } else { 0.0 }
}

/// [`fielded_dps_against`] a squad on foot: with the weapon's `target_type_table` row for
/// infantry, which an AT gun's shell or a tank's coaxial gun may have.
pub fn fielded_dps_on_foot(w: &WeaponStats, dist: f32, size: f32, armor: f32) -> f32 {
    fielded_dps_against(w, dist, size * w.infantry_acc_mult, armor) * w.infantry_dmg_mult
}

/// Seconds until a vehicle secondary fires again after a shot, counting its magazine down:
/// the shot that empties the clip takes the reload cycle ([`WeaponStats::effective_reload_cycle_secs`]),
/// every other the shot cycle, exactly like a primary. `mag_remaining == 0` is a fresh gun
/// with a full magazine.
pub fn next_secondary_cycle(
    w: &WeaponStats,
    mag_remaining: &mut u32,
    dist: f32,
    moving: bool,
    vet_cd_mult: f32,
    vet_reload_mult: f32,
) -> f32 {
    let mag = w.mag_size.max(1);
    if *mag_remaining == 0 || *mag_remaining > mag {
        *mag_remaining = mag;
    }
    *mag_remaining -= 1;
    let secs = if *mag_remaining == 0 {
        *mag_remaining = mag;
        w.effective_reload_cycle_secs(dist, vet_reload_mult)
    } else {
        w.effective_shot_cycle_secs(dist, moving, vet_cd_mult)
    };
    secs.max(crate::SIM_DT)
}

/// Milestone 48: the indirect-fire shell cycle on the raw retail fields, the same rule as
/// [`WeaponStats::mortar_shot_cycle_secs`]: every multiplayer mortar authors either a
/// cooldown (the GrW 34 and M21 half-tracks) or a reload (every crewed mortar), never both,
/// so both are waited out after each shell.
impl RetailWeaponCycle {
    /// A weapon that only scatters its shells (accuracy `0 / 0 / 0`) and deals damage.
    pub fn is_indirect(&self) -> bool {
        self.damage > 0.0
            && self.accuracy.near <= 0.0
            && self.accuracy.mid <= 0.0
            && self.accuracy.far <= 0.0
    }

    /// Shell-to-shell seconds of an indirect-fire weapon at `band`.
    pub fn indirect_cycle_secs(&self, band: usize) -> f32 {
        self.shot_cycle_secs(band)
            + self.reload_duration * self.reload_mult.band(band) / self.shots_per_clip() as f32
    }
}
