//! The healing auras of medics and ambulances: how much they mend and how long a squad must be
//! out of the fight first.
//!
//! Read from `aura/**` and `abilities/**` ([`live_auras`], into [`crate::ArmyStatsDb::heal_auras`]). Without the
//! game the table comes from `retail_heal_auras.json`, which the same loader writes:
//! `cargo test -p poz2-sim --lib regenerate_heal_auras -- --ignored`.

use std::collections::BTreeMap;

use poz2_rgd::{RgdTable, RgdValue};
use poz2_vfs::Vfs;
use serde::{Deserialize, Serialize};

use crate::stats::read_rgd;
use crate::{dist_sq, Squad, SIM_DT, SIM_TICK_HZ};

/// The Commissar's and the Infantry Section's medic.
pub(crate) const TIMED_HEAL: &str = "tommy_medic_healing_aura_mp";
/// The station the British medics set up.
pub(crate) const MEDIC_STATION: &str = "medic_healing_aura_mp";
/// The WC54 and the Opel Blitz.
pub(crate) const AMBULANCE: &str = "ambulance_healing_aura_mp";

/// Carried by the medics of a station ([`crate::attendants`]).
pub(crate) const MEDICS: &str = "healing_aura_medics_mp";
/// The dismounted US medics: a script heals, so only its calm is known.
pub(crate) const US_MEDICS: &str = "medic_auto_heal_mp";

/// One aura.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HealAura {
    /// `health_regeneration_modifier` `addition`
    /// ([`crate::abilities::ability_orders::REGEN_PER_SEC`] of them a second).
    pub regen: f32,
    /// `required_not` of `in_combat_since` (s).
    pub calm_secs: f32,
    /// The ability that lays it asks for `not` `is_in_hold`: nobody in a vehicle or a house.
    #[serde(default)]
    pub spares_held: bool,
}

/// The abilities that lay an aura, and the one they lay.
const LAID_BY: [&str; 4] =
    ["opel_heal_area", "ambulance_heal_area", "medic_area_heal", "brit_medic_tommy_timed_area_heal_mp"];

/// An `add_aura`.
pub(crate) struct LaidAura {
    pub aura: String,
    /// Its `target_info` leaves out who is held.
    spares_held: bool,
    /// `area_info/radius` (m).
    pub radius_m: Option<f32>,
}

/// The aura `t` lays.
pub(crate) fn laid(t: &RgdTable) -> Option<LaidAura> {
    fn spares(t: &RgdTable) -> bool {
        let is = |path: &[&str], file: &str| t.get_path(path).and_then(RgdValue::as_str).is_some_and(|r| r.ends_with(file));
        is(&["$REF"], "\\not.lua") && is(&["target_info", "$REF"], "\\is_in_hold.lua")
            || t.entries.iter().filter_map(|e| e.value.as_table()).any(spares)
    }
    if let (Some(aura), Some(target)) = (t.get("aura").and_then(RgdValue::as_str), t.get("target_info").and_then(RgdValue::as_table)) {
        return Some(LaidAura {
            aura: aura.rsplit(['/', '\\']).next()?.trim_end_matches(".rgd").to_string(),
            spares_held: spares(target),
            radius_m: t.get_path(&["area_info", "radius"]).and_then(RgdValue::as_f32),
        });
    }
    t.entries.iter().filter_map(|e| e.value.as_table()).find_map(laid)
}

impl HealAura {
    /// Whether a squad last in combat at `last` is out of it long enough at `tick`.
    pub(crate) fn calm(&self, last: Option<u64>, tick: u64) -> bool {
        last.is_none_or(|t| tick.saturating_sub(t) as f32 >= self.calm_secs * SIM_TICK_HZ as f32)
    }
}

/// A place that heals.
pub(crate) struct HealZone {
    pub team: crate::TeamId,
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    /// Hit points a second for every man.
    pub rate: f32,
    pub aura: HealAura,
}

fn read(t: &RgdTable, aura: &mut HealAura) {
    let num = |k: &str| t.get(k).and_then(RgdValue::as_f32);
    if t.get("$REF").and_then(RgdValue::as_str).is_some_and(|r| r.ends_with("\\health_regeneration_modifier.lua")) {
        aura.regen += num("value").unwrap_or(0.0);
    }
    aura.calm_secs = aura.calm_secs.max(num("in_combat_since").unwrap_or(0.0));
    t.entries.iter().filter_map(|e| e.value.as_table()).for_each(|sub| read(sub, aura));
}

/// The auras of the installed game this build gives a squad.
pub(crate) fn live_auras(vfs: &Vfs) -> BTreeMap<String, HealAura> {
    let mut auras: BTreeMap<String, HealAura> = BTreeMap::new();
    let mut spare = Vec::new();
    vfs.iter()
        .filter(|e| e.vfs_path.starts_with("attrib/aura/") || e.vfs_path.starts_with("attrib/abilities/"))
        .filter_map(|e| {
            let stem = e.vfs_path.rsplit('/').next()?.strip_suffix(".rgd")?;
            if LAID_BY.contains(&stem) {
                spare.extend(laid(&read_rgd(vfs, &e.vfs_path)?.root).filter(|a| a.spares_held));
            }
            if ![TIMED_HEAL, MEDIC_STATION, AMBULANCE, MEDICS, US_MEDICS].contains(&stem) {
                return None;
            }
            let file = read_rgd(vfs, &e.vfs_path)?;
            let mut aura = HealAura { regen: 0.0, calm_secs: 0.0, spares_held: false };
            read(&file.root, &mut aura);
            Some((stem.to_string(), aura))
        })
        .for_each(|(stem, aura)| {
            auras.insert(stem, aura);
        });
    for LaidAura { aura, .. } in spare {
        if let Some(aura) = auras.get_mut(&aura) {
            aura.spares_held = true;
        }
    }
    auras
}

/// The table embedded for worlds with no installed game.
pub(crate) fn offline_table() -> BTreeMap<String, HealAura> {
    serde_json::from_str(include_str!("../retail_heal_auras.json")).unwrap_or_default()
}

impl Squad {
    /// A tick of every man mending `hp_per_sec`.
    pub(crate) fn mend(&mut self, hp_per_sec: f32) {
        let full = self.hp_per_model;
        for hp in self.model_hps.iter_mut().filter(|hp| **hp < full) {
            *hp = (*hp + hp_per_sec * SIM_DT).min(full);
        }
        self.current_model_hp = self.model_hps.last().copied().unwrap_or(full);
    }
}

impl crate::SimWorld {
    /// The aura `stem`; one that heals nothing where a mod took it out.
    pub(crate) fn heal_aura(&self, stem: &str) -> HealAura {
        self.stats.heal_auras.get(stem).copied().unwrap_or(HealAura { regen: 0.0, calm_secs: 0.0, spares_held: false })
    }

    /// Mend the infantry in `zones`, each squad by the best one it is calm enough for.
    pub(crate) fn heal_in_zones(&mut self, zones: &[HealZone]) {
        if zones.is_empty() {
            return;
        }
        let tick = self.tick;
        for s in self.squads.values_mut().filter(|s| s.models > 0 && s.role.is_infantry()) {
            let held = s.boarded_in.is_some() || s.garrisoned_in.is_some();
            let rate = zones
                .iter()
                .filter(|z| z.team == s.team && dist_sq(z.x, z.z, s.x, s.z) <= z.radius * z.radius)
                .filter(|z| !(held && z.aura.spares_held))
                .filter(|z| z.aura.calm(s.last_combat_tick, tick))
                .map(|z| z.rate)
                .fold(0.0, f32::max);
            if rate > 0.0 {
                s.mend(rate);
            }
        }
    }
}
