//! What a squad's model shows: skirts, pintle guns and upgrade parts.
//!
//! * visual states: `animator_set_state` actions in `squad_veterancy_ext` ranks, in the
//!   entity's `action_apply_ext` (spawn) and in `upgrade_bag.actions`;
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use std::collections::BTreeSet;

use poz2_rgd::{RgdTable, RgdValue};
use poz2_vfs::Vfs;
use serde::{Deserialize, Serialize};
use crate::{dist_sq, Squad, SquadUpgrade};
use crate::stats::{read_rgd, RgdPathIndex};
use crate::vehicles::vehicle_secondary_weapons::{
    decode_upgrade, SecondaryMount, VehicleSecondaryWeapon,
};

/// Every `animator_set_state` action under `t` (recursively, requirement actions included).
pub(crate) fn walk_animator_states(t: &RgdTable, out: &mut Vec<AnimatorState>) {
    if t.get("$REF").and_then(RgdValue::as_str) == Some("action\\animator_set_state.lua") {
        let machine = t
            .get("state_machine_name")
            .and_then(RgdValue::as_str)
            .unwrap_or("");
        let state = t
            .get("do_action_state_name")
            .and_then(RgdValue::as_str)
            .unwrap_or("");
        if !machine.is_empty() {
            out.push(AnimatorState {
                machine: machine.to_string(),
                state: state.to_string(),
            });
        }
        return;
    }
    for e in &t.entries {
        if let Some(sub) = e.value.as_table() {
            walk_animator_states(sub, out);
        }
    }
}

/// The retail upgrade file for `stem`, preferring `race`'s folder.
pub(crate) fn upgrade_root(vfs: &Vfs, idx: &RgdPathIndex, stem: &str, race: &str) -> Option<RgdTable> {
    let paths = idx.upgrades.get(stem)?;
    let path = paths
        .iter()
        .find(|p| p.split('/').nth(2) == Some(race))
        .or_else(|| paths.first())?;
    Some(read_rgd(vfs, path)?.root)
}

/// The upgrades an entity applies to itself the moment it is fielded (`action_apply_ext`
/// `upgrade_add`).
pub(crate) fn spawn_upgrade_stems(ebps: &RgdTable) -> Vec<String> {
    let mut stems = Vec::new();
    if let Some(actions) = ebps
        .get_path(&["action_apply_ext", "actions"])
        .and_then(RgdValue::as_table)
    {
        for t in actions
            .get_all("upgrade_add")
            .filter_map(RgdValue::as_table)
        {
            match t.get("upgrade").and_then(RgdValue::as_str) {
                Some(s) => stems.push(s.to_ascii_lowercase()),
                // Several `upgrade_add` actions come as a list.
                None => stems.extend(
                    t.entries
                        .iter()
                        .filter_map(|e| e.value.as_table()?.get("upgrade")?.as_str())
                        .map(str::to_ascii_lowercase),
                ),
            }
        }
    }
    stems.retain(|s| !s.is_empty());
    stems
}

// ---------------------------------------------------------------------------------------
// Visual states (Milestone 37 contract)
// ---------------------------------------------------------------------------------------

/// One retail `animator_set_state` action: state machine and the state it switches to.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default)]
pub struct AnimatorState {
    pub machine: String,
    pub state: String,
}

impl AnimatorState {
    fn switched_on(&self) -> bool {
        let s = self.state.to_ascii_lowercase();
        !matches!(s.as_str(), "" | "off" | "false" | "0" | "hidden")
    }

    /// Armour skirts / Schürzen / shields: retail `upgrade_armor` (Panzer IV, Jagdpanzer IV,
    /// side-skirt upgrades), `Upgrade_Armor` (Panther), `Upgrade_Armour` (StuG III, Ostwind,
    /// Elefant), `Upgrade_Shields` (Brummbär).
    pub fn is_skirts(&self) -> bool {
        let m = self.machine.to_ascii_lowercase();
        self.switched_on()
            && (matches!(
                m.as_str(),
                "upgrade_armor" | "upgrade_armour" | "upgrade_shields"
            ) || m.contains("skirt")
                || m.contains("schurzen"))
    }

    /// Sherman bulldozer blade (`tank_variation` = `dozer`).
    pub fn is_dozer(&self) -> bool {
        self.state.eq_ignore_ascii_case("dozer")
            || self.machine.to_ascii_lowercase().contains("dozer")
    }

    /// Camouflage netting on a vehicle or gun.
    pub fn is_camo_net(&self) -> bool {
        let m = self.machine.to_ascii_lowercase();
        self.switched_on() && (m.contains("camo") || m.contains("net_"))
    }
}

/// The pintle or cupola machine gun model a vehicle shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum PintleVisualKind {
    Mg42,
    Mg34,
    Cal50,
    Dshk,
    Browning30,
    VickersK,
    Besa,
}

impl PintleVisualKind {
    /// The model a retail weapon stem shows, if it is a machine gun the renderer knows.
    pub fn from_weapon_stem(stem: &str) -> Option<Self> {
        let s = stem.to_ascii_lowercase();
        Some(if s.contains("mg42") {
            Self::Mg42
        } else if s.contains("mg34") {
            Self::Mg34
        } else if s.contains("m2hb")
            || s.contains("50cal")
            || s.contains("50_cal")
            || s.contains(".50")
        {
            Self::Cal50
        } else if s.contains("dshk") {
            Self::Dshk
        } else if s.contains("m1919")
            || s.contains("30cal")
            || s.contains("30_cal")
            || s.contains("browning")
        {
            Self::Browning30
        } else if s.contains("vickers_k") || s.contains("vickers") {
            Self::VickersK
        } else if s.contains("besa") {
            Self::Besa
        } else {
            return None;
        })
    }
}

/// Retail visual-state triggers of a squad, read once per blueprint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct RetailVisualProfile {
    /// States the entity sets at spawn (`action_apply_ext`).
    #[serde(default)]
    pub spawn_states: Vec<AnimatorState>,
    /// States a veterancy rank sets: `(rank 1..=5, state)`.
    #[serde(default)]
    pub vet_states: Vec<(u8, AnimatorState)>,
    /// States an upgrade sets: `(upgrade stem, state)`.
    #[serde(default)]
    pub upgrade_states: Vec<(String, AnimatorState)>,
    /// A pintle fitted at the factory (Kübelwagen, scout cars, Hetzer).
    #[serde(default)]
    pub stock_pintle: Option<PintleVisualKind>,
    /// Pintles upgrades fit: `(upgrade stem, model)`.
    #[serde(default)]
    pub upgrade_pintles: Vec<(String, PintleVisualKind)>,
    /// Upgrades the squad is fielded with (`squad_upgrade_apply_ext.upgrades`): they count
    /// as installed from the moment it spawns.
    #[serde(default)]
    pub spawn_upgrades: Vec<String>,
    /// Retail `combat_ext/hardpoints` index (from 1) of the squad's main gun, when it is not
    /// the first: the Sd.Kfz. 251's and M15A1's first hardpoint holds a dummy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main_hardpoint: Option<u8>,
    /// Where that gun rests off the hull's nose (rad, to the left), when it is not ahead: the
    /// M15A1's mount looks over the tail (`combat_ext/hardpoints` `heading`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main_rest_yaw: Option<f32>,
}

impl RetailVisualProfile {
    /// The vet rank whose state turns skirts on, if a rank does.
    pub fn skirts_vet_rank(&self) -> Option<u8> {
        self.vet_states
            .iter()
            .filter(|(_, s)| s.is_skirts())
            .map(|(r, _)| *r)
            .min()
    }

    /// The upgrades that fit skirts.
    pub fn skirts_upgrades(&self) -> Vec<&str> {
        self.upgrade_states
            .iter()
            .filter(|(_, s)| s.is_skirts())
            .map(|(u, _)| u.as_str())
            .collect()
    }
}

/// What a squad looks like right now, for the Milestone 37 renderer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SquadVisualStates {
    /// Armour skirts / Schürzen are on (vet rank or upgrade).
    pub has_skirts: bool,
    /// A pintle MG is mounted and manned (factory or upgrade).
    pub pintle_weapon: Option<PintleVisualKind>,
    pub has_dozer_blade: bool,
    pub has_camo_net: bool,
    pub has_minesweeper: bool,
    /// One retail weapon stem per soldier carrying a slot weapon, in carrier order.
    pub held_slot_weapons: Vec<String>,
    /// Every retail animator state active now (spawn, reached ranks, fitted upgrades).
    pub animator_states: Vec<AnimatorState>,
}

impl Squad {
    /// Retail upgrade stems this squad holds: kit upgrades it bought plus the stems behind
    /// its legacy [`SquadUpgrade`]s.
    pub fn held_upgrade_stems(&self) -> Vec<String> {
        let mut out = self.installed_upgrades.clone();
        for u in &self.squad_upgrades {
            if let Some(stem) = legacy_upgrade_stem(*u) {
                out.push(stem.to_string());
            }
        }
        out
    }

    /// Whether the squad holds retail upgrade `stem`.
    pub fn holds_upgrade(&self, stem: &str) -> bool {
        self.installed_upgrades.iter().any(|u| u == stem)
            || self
                .squad_upgrades
                .iter()
                .any(|u| legacy_upgrade_stem(*u) == Some(stem))
    }

    /// Whether one of the machine guns and other weapons beside the main one fires at `enemy`
    /// from where the squad stands, as [`crate::SimWorld::fire_live_secondaries`] picks it.
    pub(crate) fn secondary_reaches(&self, enemy: &Squad) -> bool {
        let d2 = dist_sq(self.x, self.z, enemy.x, enemy.z);
        let yaw = (enemy.x - self.x).patan2(enemy.z - self.z);
        let bounces = |sw: &VehicleSecondaryWeapon| {
            let hull = enemy.role.is_vehicle() && enemy.armor_front > sw.weapon.pen_near * 4.0;
            sw.is_small_arms() && hull
        };
        !self.secondaries_disarmed()
            && self.secondary_weapons.iter().any(|sw| {
                self.secondary_fitted(sw)
                    && d2 <= sw.weapon.range_far.max(1.0).powi(2)
                    && !bounces(sw)
                    && self.secondary_bears(sw, yaw)
            })
    }

    /// Whether secondary weapon `sw` is fitted (factory, or its upgrade is held) and the crew
    /// has the rank for it.
    pub fn secondary_fitted(&self, sw: &VehicleSecondaryWeapon) -> bool {
        sw.unlock.open_at(self.vet_level)
            && sw
                .required_upgrade
                .as_deref()
                .is_none_or(|u| self.holds_upgrade(u))
    }

    /// Visual state for Milestone 37: skirts, pintle, dozer blade, camo net, minesweeper
    /// and the slot weapons in each carrier's hands, from the retail triggers.
    pub fn visual_states(&self) -> SquadVisualStates {
        let p = &self.retail_visuals;
        let held = self.held_upgrade_stems();
        let has = |stem: &str| held.iter().any(|h| h == stem);
        let mut states: Vec<AnimatorState> = p.spawn_states.clone();
        states.extend(
            p.vet_states
                .iter()
                .filter(|(rank, _)| *rank <= self.vet_level)
                .map(|(_, s)| s.clone()),
        );
        states.extend(
            p.upgrade_states
                .iter()
                .filter(|(u, _)| has(u))
                .map(|(_, s)| s.clone()),
        );
        let has_skirts = states.iter().any(AnimatorState::is_skirts);
        let has_dozer_blade =
            states.iter().any(AnimatorState::is_dozer) || held.iter().any(|h| h.contains("dozer"));
        let camo_upgrade = held.iter().any(|h| {
            let h = h.to_ascii_lowercase();
            h.contains("camouflage_net") || h.contains("camo_net") || h.contains("camonet")
        });
        let has_camo_net = states.iter().any(AnimatorState::is_camo_net) || camo_upgrade;
        let pintle_weapon = p
            .upgrade_pintles
            .iter()
            .find(|(u, _)| has(u))
            .map(|(_, k)| *k)
            .or(p.stock_pintle)
            .or_else(|| {
                self.secondary_weapons
                    .iter()
                    .filter(|s| s.mount == SecondaryMount::Pintle && self.secondary_fitted(s))
                    .find_map(|s| PintleVisualKind::from_weapon_stem(&s.weapon_stem))
            });
        let has_minesweeper = self.has_minesweeper
            || held
                .iter()
                .any(|h| h.contains("sweeper") || h.contains("mine_detector"));
        let mut held_slot_weapons = Vec::new();
        for sw in &self.slot_weapons {
            let stem = if sw.weapon.weapon_stem.is_empty() {
                sw.weapon.name.clone()
            } else {
                sw.weapon.weapon_stem.clone()
            };
            for _ in 0..sw.carriers.min(self.models.max(1)) {
                held_slot_weapons.push(stem.clone());
            }
        }
        if self.has_minesweeper && !held_slot_weapons.iter().any(|s| s.contains("sweeper")) {
            held_slot_weapons.push("minesweeper".to_string());
        }
        states.sort();
        states.dedup();
        SquadVisualStates {
            has_skirts,
            pintle_weapon,
            has_dozer_blade,
            has_camo_net,
            has_minesweeper,
            held_slot_weapons,
            animator_states: states,
        }
    }
}

/// Retail upgrade stem behind a legacy squad upgrade, where one exists: the squad's own
/// upgrade, or for a weapon taken from a rack the unlock research that allows it. The
/// Volksgrenadier Panzerschreck is a rack slot item with no upgrade file of its own.
pub fn legacy_upgrade_stem(u: SquadUpgrade) -> Option<&'static str> {
    Some(match u {
        SquadUpgrade::Mg42Lmg => "grenadier_mg42_lmg_mp",
        SquadUpgrade::Dp28 => "guard_dp-28_lmg_package_mp",
        SquadUpgrade::Bren => "bren_lmg_unlock_mp",
        SquadUpgrade::Bar => "bar_upgrade_mp",
        SquadUpgrade::Stg44 => "volks_stg44_upgrade",
        SquadUpgrade::Bazooka => "bazooka_upgrade_mp",
        SquadUpgrade::Piat => "piat_unlock_mp",
        SquadUpgrade::Ptrs => "ptrs_41_at_rifle_package_guard_troop_mp",
        _ => return None,
    })
}

/// Read a squad's visual triggers and upgrade-fitted vehicle weapons from the archive:
/// `squad_veterancy_ext` ranks (the race entry with the most ranks, as the loader reads
/// veterancy), the entity's `action_apply_ext`, its factory pintle, and `upgrades`.
#[allow(
    clippy::too_many_arguments,
    reason = "flat helper: bundling its inputs into a struct would only move the list"
)]
pub(crate) fn decode_visual_profile(
    vfs: &Vfs,
    idx: &RgdPathIndex,
    sbps_root: &RgdTable,
    ebps_root: Option<&RgdTable>,
    secondaries: &[VehicleSecondaryWeapon],
    upgrades: &[String],
    race: &str,
    primary_hp: u8,
) -> (RetailVisualProfile, Vec<VehicleSecondaryWeapon>) {
    let mut profile = RetailVisualProfile::default();
    if let Some(race_list) = sbps_root
        .get_path(&["squad_veterancy_ext", "race_list"])
        .and_then(RgdValue::as_table)
    {
        let mut best: Vec<(u8, AnimatorState)> = Vec::new();
        let mut best_ranks = 0usize;
        for entry in &race_list.entries {
            let Some(ranks) = entry
                .value
                .as_table()
                .and_then(|t| t.get_path(&["info", "veterancy_rank_info"]))
                .and_then(RgdValue::as_table)
            else {
                continue;
            };
            let ranks: Vec<_> = ranks.get_all("veterancy_rank").collect();
            if ranks.len() <= best_ranks {
                continue;
            }
            best_ranks = ranks.len();
            best.clear();
            for (i, rank) in ranks.iter().enumerate() {
                let Some(rt) = rank.as_table() else { continue };
                let mut out = Vec::new();
                walk_animator_states(rt, &mut out);
                for s in out {
                    best.push((u8::try_from(i + 1).unwrap_or(u8::MAX), s));
                }
            }
        }
        profile.vet_states = best;
    }
    if let Some(ebps) = ebps_root
        && let Some(actions) = ebps
            .get_path(&["action_apply_ext", "actions"])
            .and_then(RgdValue::as_table)
    {
        let mut out = Vec::new();
        walk_animator_states(actions, &mut out);
        // `army`, `Fake_Wreck` and friends are bookkeeping; keep the visible ones.
        profile.spawn_states = out
            .into_iter()
            .filter(|s| s.is_skirts() || s.is_dozer() || s.is_camo_net())
            .collect();
    }
    // Milestone 69 (BUG-280): the turret or flamers a spawn upgrade fits
    // (`upgrade_sdkfz_222_20mm`, `flammpanzerwagen_upgrade`).
    for stem in ebps_root.map(spawn_upgrade_stems).unwrap_or_default() {
        if let Some(root) = upgrade_root(vfs, idx, &stem, race)
            && let Some(actions) = root
                .get_path(&["upgrade_bag", "actions"])
                .and_then(RgdValue::as_table)
        {
            let mut out = Vec::new();
            walk_animator_states(actions, &mut out);
            profile
                .spawn_states
                .extend(out.into_iter().filter(|s| s.machine.contains("upgrade")));
        }
    }
    profile.stock_pintle = secondaries
        .iter()
        .filter(|s| s.is_stock() && s.mount == SecondaryMount::Pintle)
        .find_map(|s| PintleVisualKind::from_weapon_stem(&s.weapon_stem));
    let mut gated = Vec::new();
    let mut seen = BTreeSet::new();
    for u in upgrades {
        if !seen.insert(u.clone()) {
            continue;
        }
        let Some(up) = decode_upgrade(vfs, idx, u, race, primary_hp, ebps_root) else {
            continue;
        };
        for s in up.states {
            profile.upgrade_states.push((u.clone(), s));
        }
        if let Some(k) = up.pintle {
            profile.upgrade_pintles.push((u.clone(), k));
        }
        gated.extend(up.weapons);
    }
    (profile, gated)
}
