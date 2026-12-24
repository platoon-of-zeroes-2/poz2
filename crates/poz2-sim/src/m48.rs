//! Milestone 48: the complete weapon-timing, indirect-fire and penetration audit against
//! the live `AttribArchive.sga` (patch 4.0.24336.0), after JD's playtest note: "need more
//! things to audit and fix, such as the fire rate for all units (similar to the german
//! pioneer issue)... also, fire rates for artillery / mortar style weapons and the damage
//! they do and the wind up".
//!
//! * **Fire-rate audit.** [`RetailWeaponCycle`] reads every timing field of a weapon file on
//!   its own (aim ready / fire time and range curve, wind up and down, burst duration, rate
//!   of fire and their range curves, moving burst and cooldown multipliers, cooldown and
//!   reload with their range curves, reload frequency). [`RetailWeaponCycle::cyclic_dps`] is
//!   the retail clip formula; [`fielded_cyclic_dps`] the same formula on a loaded
//!   [`WeaponStats`]. The 163-squad gate in `m48_sim_tests` holds both to zero drift at
//!   the near, mid and far bands of every primary, secondary and slot weapon.
//! * **Indirect fire.** [`retail_barrage`] reads a barrage weapon's shells, salvo interval,
//!   wind up, range, scatter, flight, blast and building damage straight from the archive.
//! * **Penetration.** [`RetailPenetration`] holds near / mid / far penetration, the
//!   deflection damage a bounce still deals and the shot's rear-armor outcome against a
//!   target.

use poz2_rgd::{RgdTable, RgdValue};
use poz2_vfs::Vfs;
use serde::{Deserialize, Serialize};

use crate::stats::{WeaponStats, fixup_distance_breakpoints, read_rgd};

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
    pub has_deflection_damage: bool,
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
        let has_defl = wb
            .get("has_deflection_damage")
            .map(|v| {
                v.as_bool()
                    .or_else(|| v.as_f32().map(|x| x > 0.0))
                    .unwrap_or(false)
            })
            .unwrap_or(true);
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
            deflection_damage_multiplier: if has_defl {
                num(&["deflection_damage_multiplier"])
                    .unwrap_or(0.0)
                    .max(0.0)
            } else {
                0.0
            },
            has_deflection_damage: has_defl,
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
    let mag = w.mag_size.max(1) as f32;
    let clip = (mag - 1.0) * w.effective_shot_cycle_secs(dist, false, 1.0)
        + w.effective_reload_cycle_secs(dist, 1.0);
    if clip <= 1e-4 {
        return 0.0;
    }
    w.damage * w.interp_accuracy(dist) * w.burst_rounds_exact(dist, false) * mag / clip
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

// ------------------------------------------------------------------ barrages

/// One retail barrage ability read straight from the archive: every artillery action in its
/// `action_list` (`off_map_artillery`, `artillery`, any action with `num_salvo`), each with
/// the delays wrapping it and the weapon it fires.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct RetailBarrage {
    /// `attrib/abilities/**` stem.
    pub ability: String,
    /// `ability_bag.range` and `recharge_time`.
    pub ability_range: f32,
    pub recharge_secs: f32,
    /// `ability_bag.facing_angle` (degrees): how far off the target's bearing the gun or
    /// hull may point when the barrage starts. 360: only the turret turns (M85, BUG-502).
    #[serde(default)]
    pub facing_deg: f32,
    /// The artillery actions in archive order (a ranging shot, then the main salvo, ...).
    pub groups: Vec<RetailSalvoGroup>,
}

/// One artillery action of a barrage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct RetailSalvoGroup {
    /// The action's `$REF` stem (`off_map_artillery`).
    pub action: String,
    /// The fired weapon's stem (empty when the action fires a hardpoint, see
    /// [`Self::use_hardpoint`]).
    pub weapon: String,
    pub use_hardpoint: Option<u8>,
    /// `num_salvo`: salvos fired (each one burst of the weapon).
    pub num_salvo: f32,
    /// Seconds of the `delay` actions wrapping the action: the prep before it fires.
    pub prep_delay_secs: f32,
    /// `time_range_between_shells` (min + max) / 2, when the action states it.
    pub shell_interval_secs: Option<f32>,
    /// `time_range_between_shells` min and max: each gap is drawn from it (M85, BUG-509).
    #[serde(default)]
    pub shell_interval_range: Option<(f32, f32)>,
    /// The action's `radius`: the scatter disc of an off-map strike (m).
    pub radius: f32,
    /// An enclosing `overwatch_action` fires the action again every `interval` s for its
    /// `duration` (Sector and Zeroing Artillery, Overwatch strikes): `(interval, duration)`.
    pub repeat: Option<(f32, f32)>,
    /// `source_offset_x` and `source_offset_y` of an off-map action (m): how far to one side
    /// of the target and how high the shell starts (M85, BUG-508).
    #[serde(default)]
    pub source_offset: Option<(f32, f32)>,
    /// What the enclosing `requirement_action` asks before the action fires (M85, BUG-510).
    #[serde(default)]
    pub gate: Option<SalvoGate>,
    /// A `creeping_barrage` action's box (M85, BUG-505).
    #[serde(default)]
    pub creep: Option<CreepBox>,
    /// A later step of a `sequence_action`: it starts once the group before it has fired
    /// (the Brummbär's two bunker busters after its first, the Firefly's second rocket).
    #[serde(default)]
    pub after_previous: bool,
    /// The fired weapon (filled by [`decode_retail_barrage`] when it names one).
    pub shell: Option<RetailShell>,
}

/// What a salvo's `requirement_action` asks for.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum SalvoGate {
    /// `required_squad_veterancy`, or `required_not` of one: checked at the order.
    VetAtLeast(u8),
    VetBelow(u8),
    /// `required_resource` munitions the player must hold when the salvo is due.
    Munitions(f32),
}

impl SalvoGate {
    /// Whether a squad of veterancy `vet` fires the salvo. A munitions gate opens later.
    pub fn open_at_order(self, vet: u8) -> bool {
        match self {
            Self::VetAtLeast(v) => vet >= v,
            Self::VetBelow(v) => vet < v,
            Self::Munitions(_) => true,
        }
    }

    /// Munitions the player must hold when the salvo is due.
    pub fn munitions(self) -> Option<f32> {
        match self {
            Self::Munitions(m) => Some(m),
            _ => None,
        }
    }
}

/// A `creeping_barrage` action: `sections` slices of a `length` x `width` m box, each taking
/// its shots for its seconds before the next one starts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct CreepBox {
    pub length: f32,
    pub width: f32,
    /// `section/num_shots` and `section/duration`.
    pub sections: Vec<(u32, f32)>,
}

impl CreepBox {
    pub fn shells(&self) -> u32 {
        self.sections.iter().map(|s| s.0).sum()
    }
}

/// Health one tick of burning ground takes: the `damage` of `halftrack_mortar_incendiary_dot_mp`,
/// the dot weapon of every incendiary round.
pub const FIRE_DOT_DAMAGE: f32 = 2.0;
/// ...and one tick of white phosphorus, whose dot weapons pierce nothing: `on_deflected_actions`
/// `damage`.
pub const PHOSPHORUS_DOT_DAMAGE: f32 = 0.75;

/// The ground a round sets alight: its weapon's `damage_over_time` (M85, BUG-515).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RetailBurn {
    /// `dots_min` to `dots_max`: how many fires it lights.
    pub dots: u32,
    /// `radius_scatter`: how far from the impact they lie (m).
    pub scatter: f32,
    /// `radius_min` to `radius_max` of each (m).
    pub radius: f32,
    /// `duration_min` to `duration_max` (s).
    pub secs: f32,
    /// Health a second each soldier in one of them loses: the dot weapon's damage every
    /// `damage_frequency` seconds, averaged over the `damage_distance_table`. (A period, not a
    /// rate: white phosphorus has 0.2, and slows for the 1 s after each tick.)
    pub dps: f32,
    /// White phosphorus: it slows soldiers and silences vehicles too.
    pub phosphorus: bool,
}

impl RetailBurn {
    fn read(wb: &RgdTable) -> Option<Self> {
        let dot = wb.get("damage_over_time").and_then(RgdValue::as_table)?;
        let weapon = dot.get("dot_weapon").and_then(RgdValue::as_str)?;
        let num = |k: &str| dot.get(k).and_then(RgdValue::as_f32).unwrap_or(0.0);
        let mean = |k: &str| (num(&format!("{k}_min")) + num(&format!("{k}_max"))) * 0.5;
        let (every, radius) = (num("damage_frequency"), mean("radius"));
        if weapon.is_empty() || every <= 0.0 || radius <= 0.0 {
            return None;
        }
        let phosphorus = weapon.contains("phosph");
        let tick = if phosphorus {
            PHOSPHORUS_DOT_DAMAGE
        } else {
            FIRE_DOT_DAMAGE
        };
        // Bands of the distance table, each from its own `min_distance` outward.
        let mut bands: Vec<(f32, f32)> = dot
            .get("damage_distance_table")
            .and_then(RgdValue::as_table)
            .map(|t| {
                t.entries
                    .iter()
                    .filter_map(|e| e.value.as_table())
                    .filter_map(|row| {
                        let of = |k: &str| row.get(k).and_then(RgdValue::as_f32);
                        Some((of("min_distance")?, of("final_damage_multiplier")?))
                    })
                    .filter(|(from, _)| (0.0..radius).contains(from))
                    .collect()
            })
            .unwrap_or_default();
        bands.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut share = 0.0;
        let mut from = (0.0f32, 1.0f32);
        for band in bands.into_iter().chain([(radius, 0.0)]) {
            share += from.1 * (band.0 * band.0 - from.0 * from.0) / (radius * radius);
            from = band;
        }
        Some(Self {
            dots: mean("dots").round().max(1.0) as u32,
            scatter: num("radius_scatter").max(0.0),
            radius,
            secs: mean("duration"),
            dps: tick / every * share,
            phosphorus,
        })
    }
}

/// Longest any box of `t`'s `spawn_entity` actions that blocks sight stands (s).
fn sight_block_secs(t: &RgdTable) -> f32 {
    let own = t
        .get("entity_blueprint")
        .and_then(RgdValue::as_str)
        .filter(|e| e.contains("los_block"))
        .and_then(|_| t.get("duration").and_then(RgdValue::as_f32))
        .unwrap_or(0.0);
    t.entries
        .iter()
        .filter_map(|e| e.value.as_table())
        .map(sight_block_secs)
        .fold(own, f32::max)
}

/// The barrage weapon's shell: timing, blast and scatter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct RetailShell {
    pub cycle: RetailWeaponCycle,
    pub range_min: f32,
    /// `area_effect.area_info.radius` (m) and its `distance` / `damage` bands.
    pub aoe_radius: f32,
    /// `area_effect/aoe_penetration/near` (BUG-377).
    #[serde(default)]
    pub blast_pen: f32,
    pub aoe_distance: Nmf,
    pub aoe_damage: Nmf,
    pub aoe_max_members: i32,
    /// `area_effect.building_damage` near / mid / far multipliers.
    pub building_damage: Nmf,
    /// `suppression.amount` times the infantry `target_type_table` multiplier.
    pub suppression: f32,
    pub scatter_angle_deg: f32,
    pub scatter_distance_max: f32,
    pub scatter_distance_ratio: f32,
    pub projectile: String,
    pub projectile_speed: f32,
    /// `area_effect.damage_friendly` bands: the firer's own side's share (M85, BUG-503).
    #[serde(default)]
    pub friendly: Nmf,
    /// `area_effect.aoe_penetration` bands.
    #[serde(default)]
    pub aoe_pen: Nmf,
    /// `area_effect.suppression` bands: shares of [`Self::suppression`].
    #[serde(default)]
    pub aoe_suppression: Nmf,
    /// `cover_table`.
    #[serde(default)]
    pub cover: crate::stats::WeaponCoverTable,
    /// `target_type_table` rows that change damage, accuracy or penetration.
    #[serde(default)]
    pub rows: Vec<crate::m70_structures::StructureRow>,
    /// `scatter.distance_scatter_offset`: the share of the depth scatter that never falls
    /// short.
    #[serde(default)]
    pub scatter_distance_offset: f32,
    /// `scatter.fow_angle_multiplier` / `fow_distance_multiplier`: wider at a target the
    /// firer's side does not see.
    #[serde(default)]
    pub fow_angle_mult: f32,
    #[serde(default)]
    pub fow_distance_mult: f32,
    /// The projectile's arc, when it is an artillery round.
    #[serde(default)]
    pub arc: Option<crate::m49::ArtilleryArc>,
    /// `projectile_ext.delay_detonate_time`: seconds it lies in the ground before it bursts.
    #[serde(default)]
    pub fuse_secs: f32,
    /// `tracking.normal.speed_vertical` (degrees a second): how fast the tube or rack rises.
    #[serde(default)]
    pub elevate_deg_per_sec: f32,
    /// `suppression.target_suppressed_multipliers` / `target_pinned_multipliers`
    /// `.suppression_multiplier`.
    #[serde(default)]
    pub state_suppression: (f32, f32),
    /// The ground it sets alight.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub burn: Option<RetailBurn>,
    /// Seconds the smoke it leaves blocks sight (`smoke_mortar_los_block`); 0 without any.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub smoke_secs: f32,
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

impl RetailShell {
    pub fn from_weapon_bag(vfs: &Vfs, stem: &str, wb: &RgdTable) -> Self {
        let num = |p: &[&str]| wb.get_path(p).and_then(RgdValue::as_f32);
        let infantry_supp = wb
            .get("target_type_table")
            .and_then(RgdValue::as_table)
            .and_then(|t| {
                t.entries.iter().find_map(|e| {
                    let row = e.value.as_table()?;
                    (row.get("unit_type").and_then(RgdValue::as_str)? == "infantry")
                        .then(|| {
                            row.get_path(&["weapon_multipliers", "suppression_multiplier"])
                                .and_then(RgdValue::as_f32)
                        })
                        .flatten()
                })
            })
            .unwrap_or(1.0);
        let projectile = wb
            .get_path(&["projectile", "projectile"])
            .and_then(RgdValue::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let round = (!projectile.is_empty())
            .then(|| read_rgd(vfs, &format!("attrib/ebps/projectile/{projectile}.rgd")))
            .flatten();
        let of_round = |k: &str| {
            round
                .as_ref()
                .and_then(|r| r.root.get_path(&["projectile_ext", k]))
                .and_then(RgdValue::as_f32)
                .unwrap_or(0.0)
        };
        let projectile_speed = of_round("speed");
        let ae = wb.get("area_effect").and_then(RgdValue::as_table);
        let ae_tab = |k: &str| ae.and_then(|a| a.get(k)).and_then(RgdValue::as_table);
        Self {
            cycle: RetailWeaponCycle::from_weapon_bag(stem, wb),
            range_min: num(&["range", "min"]).unwrap_or(0.0),
            blast_pen: num(&["area_effect", "aoe_penetration", "near"]).unwrap_or(0.0),
            aoe_radius: num(&["area_effect", "area_info", "radius"]).unwrap_or(0.0),
            aoe_distance: Nmf::read(ae_tab("distance"), 0.0),
            aoe_damage: Nmf::read(ae_tab("damage"), 0.0),
            aoe_max_members: ae
                .and_then(|a| a.get("damage_max_members_per_squad"))
                .and_then(|v| v.as_i32().or_else(|| v.as_f32().map(|f| f.round() as i32)))
                .unwrap_or(-1),
            building_damage: Nmf::read(ae_tab("building_damage"), 1.0),
            suppression: num(&["suppression", "amount"]).unwrap_or(0.0).max(0.0) * infantry_supp,
            scatter_angle_deg: num(&["scatter", "angle_scatter"]).unwrap_or(0.0),
            scatter_distance_max: num(&["scatter", "distance_scatter_max"]).unwrap_or(0.0),
            scatter_distance_ratio: num(&["scatter", "distance_scatter_ratio"]).unwrap_or(0.0),
            projectile_speed,
            friendly: Nmf::read(ae_tab("damage_friendly"), 0.0),
            aoe_pen: Nmf::read(ae_tab("aoe_penetration"), 0.0),
            aoe_suppression: Nmf::read(ae_tab("suppression"), 0.0),
            cover: crate::stats::read_cover_table(wb),
            rows: crate::stats::read_target_rows(wb)
                .into_iter()
                .filter(|r| r.accuracy != 1.0 || r.damage != 1.0 || r.penetration != 1.0)
                .collect(),
            scatter_distance_offset: num(&["scatter", "distance_scatter_offset"]).unwrap_or(0.0),
            fow_angle_mult: num(&["scatter", "fow_angle_multiplier"]).unwrap_or(1.0),
            fow_distance_mult: num(&["scatter", "fow_distance_multiplier"]).unwrap_or(1.0),
            arc: round
                .as_ref()
                .and_then(|r| crate::m49::ArtilleryArc::read(&r.root)),
            fuse_secs: of_round("delay_detonate_time").max(0.0),
            elevate_deg_per_sec: num(&["tracking", "normal", "speed_vertical"]).unwrap_or(0.0),
            state_suppression: {
                let share =
                    |k: &str| num(&["suppression", k, "suppression_multiplier"]).unwrap_or(1.0);
                (
                    share("target_suppressed_multipliers"),
                    share("target_pinned_multipliers"),
                )
            },
            burn: RetailBurn::read(wb),
            smoke_secs: round
                .as_ref()
                .and_then(|r| r.root.get("explosion_ext"))
                .and_then(RgdValue::as_table)
                .map_or(0.0, sight_block_secs),
            projectile,
        }
    }

    /// Rounds one salvo fires: `round(burst.duration * rate_of_fire)` for a burst weapon
    /// (a rocket rack's ripple), else `1`.
    pub fn rounds_per_salvo(&self) -> f32 {
        if self.cycle.can_burst {
            (self.cycle.burst_duration * self.cycle.burst_rate_of_fire)
                .round()
                .max(1.0)
        } else {
            1.0
        }
    }

    /// Mean salvo-to-salvo seconds with no range curve: `fire_aim + wind_up + burst +
    /// wind_down` and the rest ([`RetailWeaponCycle::mean_rest_secs`]).
    pub fn flat_cycle_secs(&self) -> f32 {
        let c = &self.cycle;
        c.fire_aim + c.wind_up + c.burst_duration + c.wind_down + c.mean_rest_secs()
    }

    /// Seconds before the first shell leaves: `ready_aim_time + wind_up`.
    pub fn windup_secs(&self) -> f32 {
        self.cycle.ready_aim + self.cycle.wind_up
    }
}

impl RetailSalvoGroup {
    /// Shells one firing of the action lands: salvos times the rounds of one salvo. An
    /// `off_map_artillery` salvo is one shell, whatever burst its weapon file kept from the
    /// machine gun it was copied from (M85, BUG-513: nine smoke bombs fell for each).
    pub fn shells_per_firing(&self) -> u32 {
        let per = self
            .shell
            .as_ref()
            .filter(|_| self.action != "off_map_artillery")
            .map_or(1.0, RetailShell::rounds_per_salvo);
        (self.num_salvo * per).round().max(0.0) as u32
    }

    /// Times the action fires: once, or every `overwatch` interval for its duration.
    pub fn firings(&self) -> u32 {
        match self.repeat {
            Some((every, dur)) if every > 0.0 => (dur / every).floor().max(1.0) as u32,
            _ => 1,
        }
    }

    pub fn shells(&self) -> u32 {
        self.shells_per_firing() * self.firings()
    }

    /// Seconds between two shells of one firing: the action's own range, else the shell
    /// weapon's cycle.
    pub fn interval_secs(&self) -> f32 {
        self.shell_interval_secs
            .or_else(|| self.shell.as_ref().map(RetailShell::flat_cycle_secs))
            .unwrap_or(0.0)
    }

    /// Seconds from the order to each shell leaving, `time_scale` stretching the intervals
    /// (the `ability_duration_time_modifier` bulletins): the prep delay and the shell's
    /// ready-aim and wind-up, then one shell per interval, each repeat `overwatch` interval
    /// later. The gaps are the mean ones; [`Self::fire_times_with`] draws them.
    pub fn fire_times(&self, time_scale: f32) -> Vec<f32> {
        self.fire_times_with(time_scale, || 0.5)
    }

    /// [`Self::fire_times`] with each gap drawn by `roll` (0 to 1) from
    /// `time_range_between_shells_min` .. `_max` (M85, BUG-509).
    pub fn fire_times_with(&self, time_scale: f32, mut roll: impl FnMut() -> f32) -> Vec<f32> {
        let start =
            self.prep_delay_secs + self.shell.as_ref().map_or(0.0, RetailShell::windup_secs);
        let per = self.shells_per_firing();
        let every = self.repeat.map_or(0.0, |r| r.0);
        let (lo, hi) = self
            .shell_interval_range
            .unwrap_or((self.interval_secs(), self.interval_secs()));
        let mut out = Vec::with_capacity(self.shells() as usize);
        for f in 0..self.firings() {
            let mut at = start + f as f32 * every * time_scale;
            for k in 0..per {
                if k > 0 {
                    at += (lo + (hi - lo) * roll()) * time_scale;
                }
                out.push(at);
            }
        }
        out
    }

    /// Seconds an off-map shell of the action falls, from `source_offset` to the target;
    /// `None` when its projectile has no arc (bombs, leaflets).
    pub fn drop_secs(&self) -> Option<f32> {
        let arc = self
            .shell
            .as_ref()?
            .arc
            .filter(|a| a.gravity >= crate::m85_indirect::ARC_MIN_GRAVITY)?;
        let (side, height) = self
            .source_offset
            .filter(|(_, height)| *height > 0.0)
            .unwrap_or(OFFMAP_SOURCE_OFFSET_M);
        Some(arc.drop_secs(side, height))
    }

    /// The shell's damage (`0` for smoke or when the weapon was not read).
    pub fn damage(&self) -> f32 {
        self.shell.as_ref().map_or(0.0, |s| s.cycle.damage)
    }
}

impl RetailBarrage {
    /// Shells the whole barrage lands.
    pub fn shells(&self) -> u32 {
        self.groups.iter().map(RetailSalvoGroup::shells).sum()
    }

    /// The first artillery action.
    pub fn first(&self) -> Option<&RetailSalvoGroup> {
        self.groups.first()
    }

    /// The heaviest shell any action fires.
    pub fn max_damage(&self) -> f32 {
        self.groups
            .iter()
            .map(RetailSalvoGroup::damage)
            .fold(0.0, f32::max)
    }
}

fn ref_stem(t: &RgdTable) -> String {
    t.get("$REF")
        .and_then(RgdValue::as_str)
        .unwrap_or("")
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .trim_end_matches(".lua")
        .to_string()
}

/// `slot_item:<stem>` in [`RetailSalvoGroup::weapon`]: the round is the accessory weapon of a
/// slot item (`use_accessory_weapon`), not yet looked up.
pub(crate) const SLOT_ITEM_WEAPON: &str = "slot_item:";

/// What wraps an action on the way down an ability's `action_list`.
#[derive(Clone, Copy, Default)]
struct Wrap {
    delay: f32,
    repeat: Option<(f32, f32)>,
    gate: Option<SalvoGate>,
    /// Read `creeping_barrage` and `use_accessory_weapon` actions too.
    wide: bool,
}

/// What a `requirement_table` asks of the caster or its owner, when it is something a salvo
/// waits for (veterancy, munitions in hand).
fn read_salvo_gate(requirements: &RgdTable) -> Option<SalvoGate> {
    requirements.entries.iter().find_map(|e| {
        let r = e.value.as_table()?;
        match ref_stem(r).as_str() {
            "required_squad_veterancy" => r
                .get("veterancy_rank")
                .and_then(RgdValue::as_f32)
                .filter(|v| *v > 0.0)
                .map(|v| SalvoGate::VetAtLeast(v.round() as u8)),
            "required_not" => match read_salvo_gate(r.get("requirement_table")?.as_table()?)? {
                SalvoGate::VetAtLeast(v) => Some(SalvoGate::VetBelow(v)),
                SalvoGate::VetBelow(v) => Some(SalvoGate::VetAtLeast(v)),
                SalvoGate::Munitions(_) => None,
            },
            "required_resource" => r
                .get_path(&["resource", "munition"])
                .and_then(RgdValue::as_f32)
                .filter(|m| *m > 0.0)
                .map(SalvoGate::Munitions),
            _ => None,
        }
    })
}

/// A `creeping_barrage` action: its box and the tube it fires.
fn read_creeping_barrage(t: &RgdTable, wrap: Wrap) -> Option<RetailSalvoGroup> {
    fn sections(t: &RgdTable, out: &mut Vec<(u32, f32)>) {
        for e in &t.entries {
            let Some(sub) = e.value.as_table() else {
                continue;
            };
            match sub.get("num_shots").and_then(RgdValue::as_f32) {
                Some(n) => out.push((
                    n.round().max(0.0) as u32,
                    sub.get("duration")
                        .and_then(RgdValue::as_f32)
                        .unwrap_or(0.0),
                )),
                None => sections(sub, out),
            }
        }
    }
    let num = |k: &str| t.get(k).and_then(RgdValue::as_f32);
    let mut found = Vec::new();
    sections(t, &mut found);
    let creep = CreepBox {
        length: num("box_length")?,
        width: num("box_width").unwrap_or(0.0),
        sections: found,
    };
    (creep.shells() > 0).then(|| RetailSalvoGroup {
        action: ref_stem(t),
        use_hardpoint: num("hardpoint")
            .filter(|h| *h > 0.0)
            .map(|h| h.round() as u8),
        num_salvo: creep.shells() as f32,
        prep_delay_secs: wrap.delay,
        gate: wrap.gate,
        creep: Some(creep),
        ..Default::default()
    })
}

/// A `use_accessory_weapon` action: a slot item's weapon fired `number_of_shots` times.
fn read_accessory_weapon(t: &RgdTable, wrap: Wrap) -> Option<RetailSalvoGroup> {
    let shots = t.get("number_of_shots").and_then(RgdValue::as_f32)?;
    let item = t
        .get("accessory_weapon_item")
        .and_then(RgdValue::as_str)
        .map(blueprint_stem)
        .filter(|s| !s.is_empty())?;
    (shots > 0.0).then(|| RetailSalvoGroup {
        action: ref_stem(t),
        weapon: format!("{SLOT_ITEM_WEAPON}{item}"),
        num_salvo: shots,
        prep_delay_secs: wrap.delay,
        gate: wrap.gate,
        ..Default::default()
    })
}

/// The stem of a blueprint named in an attribute (`weapon\\mortar.lua`), lower case.
pub(crate) fn blueprint_stem(name: &str) -> String {
    name.rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .trim_end_matches(".lua")
        .trim_end_matches(".rgd")
        .to_ascii_lowercase()
}

fn collect_artillery(t: &RgdTable, wrap: Wrap, out: &mut Vec<RetailSalvoGroup>) {
    let kind = ref_stem(t);
    if wrap.wide && kind == "creeping_barrage" {
        out.extend(read_creeping_barrage(t, wrap));
        return;
    }
    if wrap.wide && kind == "use_accessory_weapon" {
        out.extend(read_accessory_weapon(t, wrap));
        return;
    }
    if let Some(salvo) = t.get("num_salvo").and_then(RgdValue::as_f32) {
        let weapon = ["weapon_name", "weapon", "weapon_blueprint"]
            .iter()
            .find_map(|k| {
                t.get(k)
                    .and_then(RgdValue::as_str)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or("");
        let weapon = blueprint_stem(weapon);
        let lo = t
            .get("time_range_between_shells_min")
            .and_then(RgdValue::as_f32);
        let hi = t
            .get("time_range_between_shells_max")
            .and_then(RgdValue::as_f32);
        let interval = match (lo, hi) {
            (Some(a), Some(b)) if a + b > 0.0 => Some((a + b) * 0.5),
            (Some(a), None) | (None, Some(a)) if a > 0.0 => Some(a),
            _ => None,
        };
        let off = |k: &str| t.get(k).and_then(RgdValue::as_f32);
        out.push(RetailSalvoGroup {
            action: kind,
            weapon,
            use_hardpoint: t
                .get("use_hardpoint")
                .and_then(RgdValue::as_f32)
                .filter(|h| *h > 0.0)
                .map(|h| h.round() as u8),
            num_salvo: salvo,
            prep_delay_secs: wrap.delay,
            shell_interval_secs: interval,
            shell_interval_range: interval
                .map(|mid| (lo.unwrap_or(mid), hi.unwrap_or(mid)))
                .map(|(a, b)| (a.min(b), a.max(b))),
            radius: t.get("radius").and_then(RgdValue::as_f32).unwrap_or(0.0),
            repeat: wrap.repeat,
            source_offset: off("source_offset_x").zip(off("source_offset_y")),
            gate: wrap.gate,
            creep: None,
            after_previous: false,
            shell: None,
        });
        return;
    }
    let here = if kind == "delay" {
        t.get("delay").and_then(RgdValue::as_f32).unwrap_or(0.0)
    } else {
        0.0
    };
    let repeat = if kind == "overwatch_action" {
        let every = t.get("interval").and_then(RgdValue::as_f32).unwrap_or(0.0);
        let dur = t.get("duration").and_then(RgdValue::as_f32).unwrap_or(0.0);
        (every > 0.0 && dur > 0.0)
            .then_some((every, dur))
            .or(wrap.repeat)
    } else {
        wrap.repeat
    };
    let gate = (kind == "requirement_action")
        .then(|| t.get("requirement_table").and_then(RgdValue::as_table))
        .flatten()
        .and_then(read_salvo_gate)
        .or(wrap.gate);
    let inner = Wrap {
        repeat,
        gate,
        ..wrap
    };
    if kind == "sequence_action"
        && let Some(steps) = t.get("action_list_sequences").and_then(RgdValue::as_table)
    {
        // One step after the other: a later one waits for the salvo before it.
        let first = out.len();
        for step in steps.get_all("actions").filter_map(RgdValue::as_table) {
            let from = out.len();
            collect_artillery(step, inner, out);
            if from > first
                && let Some(g) = out.get_mut(from)
            {
                g.after_previous = true;
            }
        }
        return;
    }
    let delayed = poz2_rgd::rgd_key_hash("delayed_actions");
    for e in &t.entries {
        if let Some(sub) = e.value.as_table() {
            let delay = if e.key_hash == delayed {
                wrap.delay + here
            } else {
                wrap.delay
            };
            collect_artillery(sub, Wrap { delay, ..inner }, out);
        }
    }
}

/// The artillery actions of the ability file at `path`, their weapons not looked up yet:
/// `off_map_artillery`, `artillery_attack` and any other action with `num_salvo`; `wide`
/// adds `creeping_barrage` boxes and `use_accessory_weapon` rounds (M85). `None` when it has
/// none.
pub(crate) fn read_barrage_actions(vfs: &Vfs, path: &str, wide: bool) -> Option<RetailBarrage> {
    let rgd = read_rgd(vfs, path)?;
    let bag = rgd.root.get("ability_bag").and_then(RgdValue::as_table)?;
    let mut groups = Vec::new();
    collect_artillery(
        bag.get("action_list").and_then(RgdValue::as_table)?,
        Wrap {
            wide,
            ..Default::default()
        },
        &mut groups,
    );
    if groups.is_empty() {
        return None;
    }
    let num = |k: &str| bag.get(k).and_then(RgdValue::as_f32).unwrap_or(0.0);
    Some(RetailBarrage {
        ability: path
            .rsplit('/')
            .next()
            .unwrap_or("")
            .trim_end_matches(".rgd")
            .to_string(),
        ability_range: num("range"),
        recharge_secs: num("recharge_time"),
        facing_deg: num("facing_angle"),
        groups,
    })
}

/// The shell of weapon `stem`, whose blueprint is the file at `path`.
pub(crate) fn read_shell(vfs: &Vfs, stem: &str, path: &str) -> Option<RetailShell> {
    let rgd = read_rgd(vfs, path)?;
    let bag = rgd.root.get("weapon_bag").and_then(RgdValue::as_table)?;
    Some(RetailShell::from_weapon_bag(vfs, stem, bag))
}

/// Read the barrage of the ability file at `path` and the weapons it fires (looked up by
/// stem with `weapon_path`). `None` when the ability has no artillery action.
pub fn decode_retail_barrage(
    vfs: &Vfs,
    path: &str,
    weapon_path: impl Fn(&str) -> Option<String>,
) -> Option<RetailBarrage> {
    let mut barrage = read_barrage_actions(vfs, path, false)?;
    for g in barrage.groups.iter_mut().filter(|g| !g.weapon.is_empty()) {
        g.shell = weapon_path(&g.weapon).and_then(|wp| read_shell(vfs, &g.weapon, &wp));
    }
    Some(barrage)
}

/// `source_offset_x` and `source_offset_y` of nearly every `off_map_artillery` action.
pub const OFFMAP_SOURCE_OFFSET_M: (f32, f32) = (90.0, 200.0);

/// Below this shell damage a commander's shell is a smoke or marker round.
pub const LIVE_BARRAGE_SMOKE_DAMAGE: f32 = 20.0;

/// Whether a live barrage replaces the keyword profile of a doctrine strike: it fires shells,
/// and for a smoke strike shells that hurt or screen. (A smoke strike used to throw the
/// profile's four clouds at once: M85, BUG-519.)
pub fn fires_live_barrage(effect: &crate::doctrine::DoctrineEffect, live: &RetailBarrage) -> bool {
    use crate::doctrine::{DoctrineEffect, StrikePayload};
    let DoctrineEffect::Barrage { payload, .. } = effect else {
        return false;
    };
    let acts = |g: &RetailSalvoGroup| {
        g.damage() >= LIVE_BARRAGE_SMOKE_DAMAGE || crate::m50::OffmapScreen::of(g).is_some()
    };
    live.shells() > 0 && (*payload != StrikePayload::Smoke || live.groups.iter().any(acts))
}

/// Milestone 48: a commander strike's [`crate::doctrine::DoctrineEffect::Barrage`] summed
/// from its live off-map actions (total shells, first prep delay and interval, scatter,
/// heaviest blast), for display. The sim fires the full per-action timeline
/// ([`crate::SimWorld::m48_fire_live_barrage`]).
pub fn live_barrage_effect(
    effect: crate::doctrine::DoctrineEffect,
    live: Option<&RetailBarrage>,
) -> crate::doctrine::DoctrineEffect {
    use crate::doctrine::{DoctrineEffect, StrikePayload};
    let Some(b) = live.filter(|b| fires_live_barrage(&effect, b)) else {
        return effect;
    };
    let DoctrineEffect::Barrage { payload, line, .. } = effect else {
        return effect;
    };
    let first = b.first().expect("a live barrage has an action");
    let heavy = b
        .groups
        .iter()
        .max_by(|a, c| a.damage().total_cmp(&c.damage()))
        .unwrap_or(first);
    let screen = payload == StrikePayload::Smoke && b.max_damage() < LIVE_BARRAGE_SMOKE_DAMAGE;
    DoctrineEffect::Barrage {
        shells: b.shells(),
        spread: first.radius,
        delay: first.fire_times(1.0).first().copied().unwrap_or(0.0),
        interval: first.interval_secs(),
        radius: if screen {
            crate::m50::SMOKE_ROUND_RADIUS_M
        } else {
            heavy.shell.as_ref().map_or(0.0, |s| s.aoe_radius)
        },
        damage: heavy.damage(),
        payload: if payload == StrikePayload::Smoke && !screen {
            StrikePayload::Blast
        } else {
            payload
        },
        line,
    }
}

impl crate::SimWorld {
    /// Fire a commander strike's live archive barrage at `(x, z)`: every artillery action
    /// on its own timeline (prep delay, ready-aim and wind-up, shell interval, overwatch
    /// repeats), each shell scattered uniformly in the action's `radius` disc, with its
    /// weapon's blast radius and damage. Returns `false` (nothing fired) when the keyword
    /// profile should run instead ([`fires_live_barrage`]).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn m48_fire_live_barrage(
        &mut self,
        player_id: crate::PlayerId,
        team: crate::TeamId,
        name: &str,
        row: &crate::doctrine::DoctrineAbility,
        x: f32,
        z: f32,
        duration: f32,
    ) -> bool {
        use crate::doctrine::{DoctrineEffect, StrikePayload};
        let Some(live) = self.stats.retail_barrages.get(row.rgd_path).cloned() else {
            return false;
        };
        let effect = row.effect();
        if !fires_live_barrage(&effect, &live) {
            return false;
        }
        let incendiary = matches!(
            effect,
            DoctrineEffect::Barrage {
                payload: StrikePayload::Incendiary,
                ..
            }
        );
        self.m48_fire_barrage_groups(player_id, team, name, &live, x, z, duration, incendiary, 0);
        let kind = if live.max_damage() < LIVE_BARRAGE_SMOKE_DAMAGE {
            crate::TickerKind::Xp
        } else {
            crate::TickerKind::Critical
        };
        self.push_ticker(x, z, name.to_uppercase(), kind);
        true
    }

    /// When each shell of the off-map action `g` leaves, its gaps drawn from their range.
    pub(crate) fn m48_fire_times(&mut self, g: &RetailSalvoGroup, time_scale: f32) -> Vec<f32> {
        g.fire_times_with(time_scale, || self.next_rand_f32())
    }

    /// Fire every artillery action of `live` at `(x, z)` (see [`Self::m48_fire_live_barrage`]).
    /// Smoke and marker shells are left out unless `incendiary`; so are salvos the caller's
    /// veterancy `vet` does not open (M85, BUG-510).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn m48_fire_barrage_groups(
        &mut self,
        player_id: crate::PlayerId,
        team: crate::TeamId,
        name: &str,
        live: &RetailBarrage,
        x: f32,
        z: f32,
        duration: f32,
        incendiary: bool,
        vet: u8,
    ) {
        let (hx, hz) = self
            .players
            .get(player_id as usize)
            .map_or((x, z), |p| (p.hq_x, p.hq_z));
        let len = ((x - hx).powi(2) + (z - hz).powi(2)).sqrt().max(1.0);
        let (ux, uz) = ((x - hx) / len, (z - hz) / len);
        for g in &live.groups {
            if g.gate.is_some_and(|gate| !gate.open_at_order(vet)) {
                continue;
            }
            // Milestone 50 (BUG-061): smoke and white-phosphorus shells (Assault
            // Artillery's closing screen, Mortar Cover's WP, the officers' smoke calls)
            // land at their retail times and leave smoke, and white phosphorus a burn.
            // Marker and propaganda shells are still left out.
            if !incendiary && g.damage() < LIVE_BARRAGE_SMOKE_DAMAGE {
                if let Some(kind) = crate::m50::OffmapScreen::of(g) {
                    let flight = self.m49_offmap_group_flight_secs(g);
                    self.m50_queue_screen_group(
                        kind, g, player_id, team, name, x, z, duration, flight,
                    );
                }
                continue;
            }
            let payload = if incendiary {
                crate::GrenadePayload::IncendiaryShell
            } else {
                let s = g.shell.as_ref();
                crate::GrenadePayload::Shell {
                    radius_dm: (s.map_or(0.0, |s| s.aoe_radius) * 10.0).round() as u16,
                    damage: g.damage().round() as u16,
                }
            };
            // Milestone 49 (BUG-055): each shell lands its incoming flight after it is fired,
            // and deals its weapon's retail suppression.
            let flight = self.m49_offmap_group_flight_secs(g)
                + g.shell.as_ref().map_or(0.0, |s| s.fuse_secs);
            let suppression = g.shell.as_ref().map_or(0.0, |s| s.suppression);
            let blast_pen = g.shell.as_ref().map_or(0.0, |s| s.blast_pen);
            let known = self.stats.indirect.shells.contains_key(&g.weapon);
            let mut wave = Vec::new();
            for fuse in self.m48_fire_times(g, duration) {
                let r = g.radius.max(0.0) * self.next_rand_f32().sqrt();
                let a = self.next_rand_f32() * std::f32::consts::TAU;
                let (tx, tz) = (x + r * a.sin(), z + r * a.cos());
                let id = self.next_fx_id;
                self.next_fx_id += 1;
                wave.push(id);
                if known {
                    // Milestone 85 (BUG-503): it bursts as its own weapon's shell.
                    self.m85.shells.insert(id, g.weapon.clone());
                } else {
                    if suppression > 0.0 {
                        self.m49.shell_suppression.insert(id, suppression);
                    }
                    if !incendiary && blast_pen > 0.0 {
                        self.m72.shell_pen.insert(id, blast_pen);
                    }
                }
                let fuse = fuse.max(crate::SIM_DT) + flight;
                self.grenades.push(crate::ActiveGrenade {
                    id,
                    owner_team: team,
                    start_x: tx - ux * 20.0,
                    start_z: tz - uz * 20.0,
                    target_x: tx,
                    target_z: tz,
                    fuse_total: fuse,
                    fuse_remaining: fuse,
                    payload,
                    source_player: player_id,
                    source_name: name.to_string(),
                    source_role: crate::SquadRole::LineInfantry,
                    source_mortar: true,
                    source_squad: None,
                });
            }
            if let Some(munitions) = g.gate.and_then(SalvoGate::munitions) {
                self.m85.gated.push(crate::m85_indirect::GatedWave {
                    secs: g.prep_delay_secs,
                    player: player_id,
                    munitions,
                    ids: wave,
                });
            }
        }
    }

    /// Milestone 48: a squad's off-map kit barrage (Coordinated Barrage, the WC51's 155 mm
    /// call, the Commissar's propaganda strike) fires every wave of its live archive
    /// timeline. Returns `false` when the ability is no live off-map barrage.
    pub(crate) fn m48_fire_kit_offmap_barrage(
        &mut self,
        squad_id: crate::SquadId,
        stem: &str,
        target: (f32, f32),
    ) -> bool {
        let Some(live) = self.stats.retail_kit_barrages.get(stem).cloned() else {
            return false;
        };
        let Some(sq) = self.squads.get(&squad_id) else {
            return false;
        };
        let (owner, team, name) = (sq.owner, sq.team, sq.display_name.clone());
        let vet = sq.vet_level;
        let duration = self.bulletin_target_mult(owner, stem, crate::BulletinStat::AbilityDuration);
        self.m48_fire_barrage_groups(
            owner, team, &name, &live, target.0, target.1, duration, false, vet,
        );
        true
    }
}

/// Whether a kit ability's barrage is an off-map call (every action an `off_map_artillery`
/// naming its own weapon), so it fires as a live timeline at the target rather than from
/// the squad's gun.
pub fn is_offmap_kit_barrage(b: &RetailBarrage) -> bool {
    !b.groups.is_empty()
        && b.groups.iter().all(|g| {
            g.action == "off_map_artillery" && g.use_hardpoint.is_none() && g.shell.is_some()
        })
}
