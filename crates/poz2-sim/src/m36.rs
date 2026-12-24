//! Milestone 36: live vehicle secondary weapons (hardpoints 2+ and upgrade pintles), live
//! slot weapons, the per-weapon `ShotEvent::weapon_stem`, and two contracts for the
//! renderer: [`SquadVisualStates`] (Milestone 37 models) and [`VoiceTriggerEvent`]
//! (Milestone 38 speech).
//!
//! Everything here reads patch 4.0.24336.0 `AttribArchive.sga` when it is mounted:
//!
//! * secondaries: `ebps combat_ext.hardpoints` (every named weapon outside the modeled
//!   hardpoint) and the squad's upgrades whose `slot_item_add` puts a weapon on a vehicle
//!   hardpoint (`slot_item_bag.hardpoint` > 0, the pintle MGs);
//! * visual states: `animator_set_state` actions in `squad_veterancy_ext` ranks, in the
//!   entity's `action_apply_ext` (spawn) and in `upgrade_bag.actions`;
//! * slot weapons: every `attrib/slot_item/**` `slot_item_bag.weapon.weapon`.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use poz2_rgd::{RgdTable, RgdValue};
use poz2_vfs::Vfs;
use serde::{Deserialize, Serialize};

use crate::m33::VehicleCritical;
use crate::stats::{RgdPathIndex, WeaponStats, patch_weapon_from_rgd, read_rgd};
use crate::{
    BuildingKind, CoverLevel, DamageSource, GrenadePayload, PlayerId, PointId, ShotEvent, SimWorld,
    Squad, SquadId, SquadRole, SquadUpgrade, TeamId, dist_sq, wrap_angle,
};

// ---------------------------------------------------------------------------------------
// Weapon stems
// ---------------------------------------------------------------------------------------

/// Longest weapon blueprint stem a [`WeaponStem`] holds (the longest retail stem is 52).
pub const WEAPON_STEM_MAX: usize = 63;

/// A retail weapon blueprint stem (`panzer_4_75mm_mp`) stored inline, so [`ShotEvent`]
/// stays `Copy`. Reads like a `&str` (`as_str`, `Deref`, `==`); serializes as a string.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WeaponStem {
    len: u8,
    bytes: [u8; WEAPON_STEM_MAX],
}

impl WeaponStem {
    /// No weapon (offline, legacy and scripted shots).
    pub const EMPTY: Self = Self {
        len: 0,
        bytes: [0; WEAPON_STEM_MAX],
    };

    /// `stem`, cut at [`WEAPON_STEM_MAX`] bytes on a character boundary.
    pub fn new(stem: &str) -> Self {
        let mut end = stem.len().min(WEAPON_STEM_MAX);
        while !stem.is_char_boundary(end) {
            end -= 1;
        }
        let mut bytes = [0u8; WEAPON_STEM_MAX];
        bytes[..end].copy_from_slice(&stem.as_bytes()[..end]);
        Self {
            len: end as u8,
            bytes,
        }
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..self.len as usize]).unwrap_or("")
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl Default for WeaponStem {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl std::fmt::Debug for WeaponStem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self.as_str(), f)
    }
}

impl std::fmt::Display for WeaponStem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::ops::Deref for WeaponStem {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl From<&str> for WeaponStem {
    fn from(s: &str) -> Self {
        Self::new(s)
    }
}

impl PartialEq<str> for WeaponStem {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for WeaponStem {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl Serialize for WeaponStem {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for WeaponStem {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Ok(Self::new(&s))
    }
}

/// The stem a [`ShotEvent`] reports for `w`: its retail blueprint stem, else empty.
pub fn shot_stem(w: &WeaponStats) -> WeaponStem {
    WeaponStem::new(&w.weapon_stem)
}

// ---------------------------------------------------------------------------------------
// Vehicle secondary weapons
// ---------------------------------------------------------------------------------------

/// Where a vehicle's secondary weapon sits, which sets its firing arc.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default,
)]
pub enum SecondaryMount {
    /// Coaxial with the main gun: follows the turret, ±6°.
    #[default]
    Coaxial,
    /// Bow / hull MG: follows the hull, ±18°.
    Hull,
    /// Pintle or cupola MG on top: all round.
    Pintle,
    /// Rear-facing turret MG (IS-2 rear DT): ±30° about the turret's rear.
    RearTurret,
}

impl SecondaryMount {
    /// Half of the firing arc (rad).
    pub fn half_arc_rad(self) -> f32 {
        match self {
            Self::Coaxial => crate::m26::COAX_MG_HALF_ARC_RAD,
            Self::Hull => crate::m26::HULL_MG_HALF_ARC_RAD,
            Self::Pintle => std::f32::consts::PI,
            Self::RearTurret => 30f32.to_radians(),
        }
    }

    /// The yaw the arc is centred on, from the hull and turret yaws.
    pub fn arc_center(self, hull_yaw: f32, turret_yaw: f32) -> f32 {
        match self {
            Self::Coaxial | Self::Pintle => turret_yaw,
            Self::Hull => hull_yaw,
            Self::RearTurret => turret_yaw + std::f32::consts::PI,
        }
    }

    /// Whether a target at world yaw `yaw` lies inside the arc.
    pub fn in_arc(self, hull_yaw: f32, turret_yaw: f32, yaw: f32) -> bool {
        self == Self::Pintle
            || wrap_angle(yaw - self.arc_center(hull_yaw, turret_yaw)).abs()
                <= self.half_arc_rad() + 1e-4
    }

    /// Mount of a weapon on a vehicle: by its stem first (`coax`, `hull`, `rear`, `pintle`
    /// / `top` / `turret_mounted`), then by where it hangs (on the turret: coaxial; on the
    /// hull: hull). Upgrade-fitted weapons are pintles unless their stem says otherwise.
    pub fn classify(
        weapon_stem: &str,
        parent_hardpoint: i32,
        primary_hardpoint: u8,
        from_upgrade: bool,
    ) -> Self {
        let s = weapon_stem.to_ascii_lowercase();
        let has = |k: &str| s.contains(k);
        // Hull first: retail names the Soviet bow guns `*_coaxial_vehicle_hull_mp`.
        if has("rear") {
            Self::RearTurret
        } else if has("hull") || has("bow_") {
            Self::Hull
        } else if has("coax") {
            Self::Coaxial
        } else if from_upgrade
            || has("pintle")
            || has("top_")
            || has("_top")
            || has("turret_mounted")
            || has("cupola")
            || has("commander")
        {
            Self::Pintle
        } else if parent_hardpoint == i32::from(primary_hardpoint) || has("mm_") {
            // A gun of calibre (`*_75mm_croc_mp`) rides the turret with the main weapon.
            Self::Coaxial
        } else {
            Self::Hull
        }
    }
}

/// One secondary weapon of a vehicle: a retail hardpoint other than the modeled one, or a
/// pintle a squad upgrade fits. Each fires on its own cycle at targets inside its arc.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VehicleSecondaryWeapon {
    /// 1-based `combat_ext.hardpoints` index (`slot_item_bag.hardpoint` for upgrades).
    pub hardpoint: u8,
    pub mount: SecondaryMount,
    /// Retail weapon blueprint stem (`generic_mg34_coaxial_mp`).
    pub weapon_stem: String,
    pub weapon: WeaponStats,
    /// Retail upgrade stem that fits it (`panzer_top_gunner_mp`). `None`: fitted at the
    /// factory. A gated weapon stays silent until the squad holds the upgrade.
    #[serde(default)]
    pub required_upgrade: Option<String>,
    /// Seconds until the next shot or burst.
    #[serde(default)]
    pub cooldown_secs: f32,
    /// Rounds (shots or bursts) left before a reload.
    #[serde(default)]
    pub mag_remaining: u32,
}

impl VehicleSecondaryWeapon {
    /// Fitted at the factory (no upgrade needed).
    pub fn is_stock(&self) -> bool {
        self.required_upgrade.is_none()
    }

    /// Small arms: never aimed at armour it cannot scratch.
    pub fn is_small_arms(&self) -> bool {
        self.weapon.pen_near < 10.0
    }
}

/// Dummy weapons retail fits for animation or barrage set-up only (no damage of their own).
pub fn is_dummy_weapon_stem(stem: &str) -> bool {
    let s = stem.to_ascii_lowercase();
    ["dummy", "no_fire", "nofire", "fake"]
        .iter()
        .any(|k| s.contains(k))
}

/// Read every named weapon in `combat_ext.hardpoints` outside `primary_hp`, first weapon of
/// each hardpoint, as secondaries (dummies and zero-damage weapons skipped).
pub(crate) fn decode_hardpoint_secondaries(
    vfs: &Vfs,
    idx: &RgdPathIndex,
    ebps_root: &RgdTable,
    primary_hp: u8,
    race: &str,
) -> Vec<VehicleSecondaryWeapon> {
    let mut out = Vec::new();
    // Milestone 69 (BUG-280): a spawn upgrade's gun replaces what the hardpoint lists.
    let guns = spawn_upgrade_weapons(vfs, idx, ebps_root, race);
    for (hp_num, stem) in guns.fitted.iter().filter(|f| f.0 != primary_hp) {
        if let Some(sw) = decode_secondary(
            vfs,
            idx,
            stem,
            *hp_num,
            i32::from(primary_hp),
            primary_hp,
            None,
        ) {
            out.push(sw);
        }
    }
    let Some(hardpoints) = ebps_root
        .get_path(&["combat_ext", "hardpoints"])
        .and_then(RgdValue::as_table)
    else {
        return out;
    };
    for (i, hp_entry) in hardpoints.entries.iter().enumerate() {
        let hp_num = u8::try_from(i + 1).unwrap_or(u8::MAX);
        if hp_num == primary_hp
            || guns.cleared.contains(&hp_num)
            || guns.fitted.iter().any(|f| f.0 == hp_num)
        {
            continue;
        }
        let Some(hp_tbl) = hp_entry.value.as_table() else {
            continue;
        };
        let parent = hp_tbl
            .get("parent_hardpoint")
            .and_then(RgdValue::as_f32)
            .map_or(-1, |v| v.round() as i32);
        let Some(wt) = hp_tbl.get("weapon_table").and_then(RgdValue::as_table) else {
            continue;
        };
        let stem = wt.entries.iter().find_map(|e| {
            e.value
                .as_table()?
                .get("weapon")
                .and_then(RgdValue::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_ascii_lowercase)
        });
        let Some(stem) = stem else {
            continue;
        };
        if let Some(sw) = decode_secondary(vfs, idx, &stem, hp_num, parent, primary_hp, None) {
            out.push(sw);
        }
    }
    out
}

fn decode_secondary(
    vfs: &Vfs,
    idx: &RgdPathIndex,
    stem: &str,
    hardpoint: u8,
    parent: i32,
    primary_hp: u8,
    required_upgrade: Option<String>,
) -> Option<VehicleSecondaryWeapon> {
    if is_dummy_weapon_stem(stem) {
        return None;
    }
    let path = idx.weapons.get(stem)?;
    // Ability-fired guns (barrage rockets, creeping and Victor-target shells, a petard)
    // sit on hardpoints too but never pick their own targets: retail
    // `weapon_bag.behaviour.enable_auto_target_search` false.
    let auto_target = read_rgd(vfs, path)?
        .root
        .get_path(&["weapon_bag", "behaviour", "enable_auto_target_search"])
        .and_then(RgdValue::as_bool)
        .unwrap_or(true);
    if !auto_target {
        return None;
    }
    let mut weapon = WeaponStats::default();
    patch_weapon_from_rgd(vfs, path, &mut weapon, true);
    if weapon.damage <= 0.0 || weapon.range_far <= 0.0 {
        return None;
    }
    // Small-arms secondaries are not cannons: no shell, no splash. Their blast radius is
    // the retail one (Milestone 63: 0 for a machine gun, 4 m for the Crocodile's flame sweep).
    if weapon.pen_near < 10.0 {
        weapon.is_cannon = false;
    }
    let mount = SecondaryMount::classify(stem, parent, primary_hp, required_upgrade.is_some());
    let mag = weapon.mag_size.max(1);
    Some(VehicleSecondaryWeapon {
        hardpoint,
        mount,
        weapon_stem: stem.to_string(),
        weapon,
        required_upgrade,
        cooldown_secs: 0.0,
        mag_remaining: mag,
    })
}

/// Every `slot_item_add` slot item named under `t` (recursively).
fn walk_slot_item_adds(t: &RgdTable, out: &mut Vec<String>) {
    if t.get("$REF").and_then(RgdValue::as_str) == Some("action\\slot_item_add.lua") {
        if let Some(s) = t
            .get("slot_item")
            .and_then(RgdValue::as_str)
            .filter(|s| !s.is_empty())
        {
            out.push(s.to_ascii_lowercase());
        }
        return;
    }
    for e in &t.entries {
        if let Some(sub) = e.value.as_table() {
            walk_slot_item_adds(sub, out);
        }
    }
}

/// The handheld weapons a foot squad holds from the moment it is fielded (Milestone 63):
/// `(weapon stem, slot_size, drop_rate)` of every slot item its `squad_upgrade_apply_ext`
/// upgrades add (Guards' `ptrs_41_at_rifle_package_guard_troop_mp`, Fallschirmjäger's
/// `fallschirmjager_gewhr_42_package_1`, Tank Hunters' `tommy_boys_at_rifles`) and its
/// unconditional `squad_action_apply_ext` `slot_item_add` actions (Jaeger Command G43,
/// Pathfinder scoped Garands). Items a `requirement_action` gates are not spawn items.
pub(crate) fn spawn_slot_items(
    vfs: &Vfs,
    idx: &RgdPathIndex,
    sbps: &RgdTable,
    race: &str,
) -> Vec<(String, u8, f32)> {
    let mut items = Vec::new();
    let spawn_upgrades = sbps
        .get_path(&["squad_upgrade_apply_ext", "upgrades"])
        .and_then(RgdValue::as_table);
    if let Some(t) = spawn_upgrades {
        for v in t.get_all("upgrade") {
            let mut stems = Vec::new();
            if let Some(s) = v.as_str() {
                stems.push(s.to_ascii_lowercase());
            } else if let Some(list) = v.as_table() {
                stems.extend(
                    list.entries
                        .iter()
                        .filter_map(|e| e.value.as_str())
                        .map(str::to_ascii_lowercase),
                );
            }
            for stem in stems.iter().filter(|s| !s.is_empty()) {
                let Some(root) = upgrade_root(vfs, idx, stem, race) else {
                    continue;
                };
                if let Some(actions) = root
                    .get_path(&["upgrade_bag", "actions"])
                    .and_then(RgdValue::as_table)
                {
                    walk_slot_item_adds(actions, &mut items);
                }
            }
        }
    }
    if let Some(actions) = sbps
        .get_path(&["squad_action_apply_ext", "actions"])
        .and_then(RgdValue::as_table)
    {
        for v in actions.get_all("slot_item_add") {
            if let Some(t) = v.as_table() {
                // One action, or a list of them.
                walk_slot_item_adds(t, &mut items);
            }
        }
    }
    let mut out = Vec::new();
    for item in items {
        let Some(rgd) = idx.slot_items.get(&item).and_then(|p| read_rgd(vfs, p)) else {
            continue;
        };
        let Some(bag) = rgd.root.get("slot_item_bag").and_then(RgdValue::as_table) else {
            continue;
        };
        let Some(stem) = bag
            .get_path(&["weapon", "weapon"])
            .and_then(RgdValue::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase)
        else {
            continue;
        };
        let size = bag
            .get("slot_size")
            .and_then(RgdValue::as_f32)
            .unwrap_or(0.0)
            .clamp(0.0, 255.0) as u8;
        let drop_rate = bag
            .get("drop_rate")
            .and_then(RgdValue::as_f32)
            .unwrap_or(0.0)
            .clamp(0.0, 1.0);
        out.push((stem, size, drop_rate));
    }
    out
}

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
fn upgrade_root(vfs: &Vfs, idx: &RgdPathIndex, stem: &str, race: &str) -> Option<RgdTable> {
    let paths = idx.upgrades.get(stem)?;
    let path = paths
        .iter()
        .find(|p| p.split('/').nth(2) == Some(race))
        .or_else(|| paths.first())?;
    Some(read_rgd(vfs, path)?.root)
}

/// What a spawn upgrade does to an entity's hardpoints (1-based).
#[derive(Debug, Default)]
pub(crate) struct SpawnGuns {
    /// `(hardpoint, weapon stem)` of every gun it fits.
    pub fitted: Vec<(u8, String)>,
    /// Hardpoints whose own gun it takes off.
    pub cleared: Vec<u8>,
}

/// Every `add_weapon` and `remove_weapon` action under `t` (recursively, delayed actions
/// included).
fn walk_gun_swaps(t: &RgdTable, out: &mut SpawnGuns) {
    let hardpoint = || {
        t.get("hardpoint")
            .and_then(RgdValue::as_f32)
            .unwrap_or(1.0)
            .clamp(1.0, 255.0) as u8
    };
    match t.get("$REF").and_then(RgdValue::as_str) {
        Some("action\\add_weapon.lua") => {
            if let Some(stem) = t
                .get_path(&["weapon", "weapon"])
                .and_then(RgdValue::as_str)
                .filter(|s| !s.is_empty())
            {
                out.fitted.push((hardpoint(), stem.to_ascii_lowercase()));
            }
        }
        Some("action\\remove_weapon.lua") => out.cleared.push(hardpoint()),
        _ => {
            for sub in t.entries.iter().filter_map(|e| e.value.as_table()) {
                walk_gun_swaps(sub, out);
            }
        }
    }
}

/// The upgrades an entity applies to itself the moment it is fielded (`action_apply_ext`
/// `upgrade_add`).
fn spawn_upgrade_stems(ebps: &RgdTable) -> Vec<String> {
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

/// The guns an entity's own spawn upgrades (`action_apply_ext` `upgrade_add`) fit and take
/// off the moment it is fielded (Milestone 69, BUG-280). Two units have one:
///
/// * `armored_car_sdkfz_222_mp` lists only its pintle MG34 and applies
///   `sdkfz_222_20mm_gun_mp`: the 2 cm KwK 38 takes hardpoint 1, a coaxial MG34 hardpoint 2.
/// * `halftrack_sdkfz_251_mp_2` (OKW Flammpanzerwagen) lists two MG42s and applies
///   `sdkfz_251_halftrack_flammpanzerwagen_upgrade_mp_2`: flamethrowers on hardpoints 2 and
///   4, no MG42 left.
pub(crate) fn spawn_upgrade_weapons(
    vfs: &Vfs,
    idx: &RgdPathIndex,
    ebps: &RgdTable,
    race: &str,
) -> SpawnGuns {
    let mut out = SpawnGuns::default();
    for stem in spawn_upgrade_stems(ebps) {
        if let Some(root) = upgrade_root(vfs, idx, &stem, race)
            && let Some(actions) = root
                .get_path(&["upgrade_bag", "actions"])
                .and_then(RgdValue::as_table)
        {
            walk_gun_swaps(actions, &mut out);
        }
    }
    out
}

/// What one retail upgrade does to a vehicle: the hardpoint weapons its slot items fit
/// and the animator states it sets.
pub(crate) struct UpgradeVisualsAndWeapons {
    pub weapons: Vec<VehicleSecondaryWeapon>,
    pub states: Vec<AnimatorState>,
    pub pintle: Option<PintleVisualKind>,
}

pub(crate) fn decode_upgrade(
    vfs: &Vfs,
    idx: &RgdPathIndex,
    upgrade: &str,
    race: &str,
    primary_hp: u8,
) -> Option<UpgradeVisualsAndWeapons> {
    let root = upgrade_root(vfs, idx, upgrade, race)?;
    let actions = root
        .get_path(&["upgrade_bag", "actions"])
        .and_then(RgdValue::as_table)?;
    let mut states = Vec::new();
    walk_animator_states(actions, &mut states);
    let mut items = Vec::new();
    walk_slot_item_adds(actions, &mut items);
    let mut weapons = Vec::new();
    let mut pintle = None;
    for item in items {
        let Some(path) = idx.slot_items.get(&item) else {
            continue;
        };
        let Some(rgd) = read_rgd(vfs, path) else {
            continue;
        };
        let Some(bag) = rgd.root.get("slot_item_bag").and_then(RgdValue::as_table) else {
            continue;
        };
        if let Some(on_add) = bag.get("on_add_actions").and_then(RgdValue::as_table) {
            walk_animator_states(on_add, &mut states);
        }
        let hardpoint = bag
            .get("hardpoint")
            .and_then(RgdValue::as_f32)
            .unwrap_or(0.0)
            .round();
        if hardpoint < 1.0 {
            continue;
        }
        let Some(stem) = bag
            .get_path(&["weapon", "weapon"])
            .and_then(RgdValue::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase)
        else {
            continue;
        };
        if let Some(sw) = decode_secondary(
            vfs,
            idx,
            &stem,
            hardpoint as u8,
            -1,
            primary_hp,
            Some(upgrade.to_string()),
        ) {
            if sw.mount == SecondaryMount::Pintle {
                pintle = pintle.or(PintleVisualKind::from_weapon_stem(&stem));
            }
            weapons.push(sw);
        }
    }
    // Milestone 72 (BUG-340): an upgrade may swap guns outright (the 251's flamethrowers).
    let mut guns = SpawnGuns::default();
    walk_gun_swaps(actions, &mut guns);
    for (hardpoint, stem) in guns.fitted.iter().filter(|g| g.0 != primary_hp) {
        weapons.extend(decode_secondary(
            vfs,
            idx,
            stem,
            *hardpoint,
            -1,
            primary_hp,
            Some(upgrade.to_string()),
        ));
    }
    Some(UpgradeVisualsAndWeapons {
        weapons,
        states,
        pintle,
    })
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
        let yaw = (enemy.x - self.x).atan2(enemy.z - self.z);
        let bounces = |sw: &VehicleSecondaryWeapon| {
            let hull = enemy.role.is_vehicle() && enemy.armor_front > sw.weapon.pen_near * 4.0;
            sw.is_small_arms() && hull
        };
        !self.secondaries_disarmed()
            && self.secondary_weapons.iter().any(|sw| {
                self.secondary_fitted(sw)
                    && d2 <= sw.weapon.range_far.max(1.0).powi(2)
                    && !bounces(sw)
                    && sw.mount.in_arc(self.facing_yaw, self.turret_yaw, yaw)
            })
    }

    /// Whether secondary weapon `sw` is fitted (factory, or its upgrade is held).
    pub fn secondary_fitted(&self, sw: &VehicleSecondaryWeapon) -> bool {
        sw.required_upgrade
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
        let Some(up) = decode_upgrade(vfs, idx, u, race, primary_hp) else {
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

// ---------------------------------------------------------------------------------------
// Live slot weapons
// ---------------------------------------------------------------------------------------

/// Every handheld weapon a retail slot item puts in a soldier's hands, read live: weapon
/// stem -> stats, plus slot item stem -> weapon stem.
pub(crate) fn load_live_slot_weapons(
    vfs: &Vfs,
    idx: &RgdPathIndex,
    swapped_guns: &BTreeSet<String>,
) -> (HashMap<String, WeaponStats>, BTreeMap<String, String>) {
    let mut weapons = HashMap::new();
    // Milestone 72: guns an upgrade puts on a hardpoint directly, with no slot item.
    for stem in swapped_guns {
        if let Some(path) = idx.weapons.get(stem) {
            let mut w = WeaponStats::default();
            patch_weapon_from_rgd(vfs, path, &mut w, false);
            weapons.insert(stem.clone(), w);
        }
    }
    let mut items = BTreeMap::new();
    let mut paths: Vec<(&String, &String)> = idx.slot_items.iter().collect();
    paths.sort();
    for (item, path) in paths {
        let Some(rgd) = read_rgd(vfs, path) else {
            continue;
        };
        let Some(stem) = rgd
            .root
            .get_path(&["slot_item_bag", "weapon", "weapon"])
            .and_then(RgdValue::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase)
        else {
            continue;
        };
        let Some(wpath) = idx.weapons.get(&stem) else {
            continue;
        };
        items.insert(item.clone(), stem.clone());
        if weapons.contains_key(&stem) {
            continue;
        }
        let mut w = WeaponStats::default();
        patch_weapon_from_rgd(vfs, wpath, &mut w, false);
        weapons.insert(stem, w);
    }
    (weapons, items)
}

thread_local! {
    static LIVE_SLOT_WEAPONS: RefCell<Option<Arc<HashMap<String, WeaponStats>>>> = const { RefCell::new(None) };
}

/// While alive, [`crate::stats::retail_slot_weapon`] on this thread answers from `table`
/// (a world's live slot weapons) before the embedded offline table.
pub(crate) struct LiveSlotWeaponScope {
    prev: Option<Arc<HashMap<String, WeaponStats>>>,
}

impl LiveSlotWeaponScope {
    pub(crate) fn enter(table: Option<Arc<HashMap<String, WeaponStats>>>) -> Self {
        let prev = LIVE_SLOT_WEAPONS.with(|c| std::mem::replace(&mut *c.borrow_mut(), table));
        Self { prev }
    }
}

impl Drop for LiveSlotWeaponScope {
    fn drop(&mut self) {
        let prev = self.prev.take();
        LIVE_SLOT_WEAPONS.with(|c| *c.borrow_mut() = prev);
    }
}

/// The scoped live slot weapon `stem`, if a world's live table is in scope.
pub(crate) fn scoped_live_slot_weapon(stem: &str) -> Option<WeaponStats> {
    LIVE_SLOT_WEAPONS.with(|c| c.borrow().as_ref().and_then(|t| t.get(stem).cloned()))
}

// ---------------------------------------------------------------------------------------
// Voice triggers (Milestone 38 contract)
// ---------------------------------------------------------------------------------------

/// The resource a refused order lacked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ResourceDeniedKind {
    Manpower,
    Munitions,
    Fuel,
    Popcap,
}

/// One retail CoH2 speech trigger, as it happens in the simulation. Rebuilt every tick
/// ([`SimWorld::last_voice_events`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum VoiceTriggerEvent {
    /// An enemy grenade, Molotov or satchel is in the air toward this squad.
    GrenadeIncoming {
        team: TeamId,
        target_squad: SquadId,
        x: f32,
        z: f32,
        is_satchel: bool,
    },
    /// A soldier died in combat (not one who left to crew a weapon).
    ModelLost {
        squad_id: SquadId,
        team: TeamId,
        owner: PlayerId,
        x: f32,
        z: f32,
    },
    SquadWiped {
        team: TeamId,
        owner: PlayerId,
        display_name: String,
        role: SquadRole,
        x: f32,
        z: f32,
    },
    VetGained {
        squad_id: SquadId,
        team: TeamId,
        owner: PlayerId,
        level: u8,
        x: f32,
        z: f32,
    },
    CaptureComplete {
        team: TeamId,
        point_id: u32,
        x: f32,
        z: f32,
    },
    BuildingComplete {
        owner: PlayerId,
        team: TeamId,
        kind: BuildingKind,
        x: f32,
        z: f32,
    },
    UpgradeComplete {
        squad_id: SquadId,
        owner: PlayerId,
        team: TeamId,
        upgrade_name: String,
        x: f32,
        z: f32,
    },
    VehicleCritical {
        squad_id: SquadId,
        owner: PlayerId,
        team: TeamId,
        critical: VehicleCritical,
        x: f32,
        z: f32,
    },
    RepairStarted {
        squad_id: SquadId,
        owner: PlayerId,
        team: TeamId,
        x: f32,
        z: f32,
    },
    RepairComplete {
        squad_id: SquadId,
        owner: PlayerId,
        team: TeamId,
        x: f32,
        z: f32,
    },
    /// A squad saw an enemy its team could not see a tick ago (throttled, see
    /// [`SPOTTED_PAIR_COOLDOWN_TICKS`] and [`SPOTTED_SPOTTER_COOLDOWN_TICKS`]).
    EnemySpotted {
        spotter_id: SquadId,
        spotter_team: TeamId,
        target_role: SquadRole,
        target_is_heavy: bool,
        x: f32,
        z: f32,
    },
    EnemyKilled {
        killer_id: SquadId,
        killer_team: TeamId,
        victim_role: SquadRole,
        victim_is_vehicle: bool,
        x: f32,
        z: f32,
    },
    GarrisonEnter {
        squad_id: SquadId,
        owner: PlayerId,
        x: f32,
        z: f32,
    },
    GarrisonExit {
        squad_id: SquadId,
        owner: PlayerId,
        x: f32,
        z: f32,
    },
    /// The squad took an enemy weapon: recrewed an enemy team weapon or vehicle, or picked
    /// up an enemy's dropped weapon.
    WeaponCaptured {
        squad_id: SquadId,
        owner: PlayerId,
        x: f32,
        z: f32,
    },
    /// An order was refused for want of a resource or population.
    ResourceDenied {
        owner: PlayerId,
        kind: ResourceDeniedKind,
    },
}

/// The same spotter does not call out the same target again inside 30 s.
pub const SPOTTED_PAIR_COOLDOWN_TICKS: u64 = 30 * crate::SIM_TICK_HZ as u64;
/// One squad calls out at most one sighting every 10 s.
pub const SPOTTED_SPOTTER_COOLDOWN_TICKS: u64 = 10 * crate::SIM_TICK_HZ as u64;
/// Squads within this distance (m) of a thrown grenade's landing spot hear the warning.
pub const GRENADE_WARNING_RADIUS_M: f32 = 8.0;
/// A heavy target for the "heavy armour" callouts: retail heavy tanks carry 1000 HP or more.
pub const HEAVY_TARGET_HP: f32 = 1000.0;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct SquadSnap {
    owner: PlayerId,
    team: TeamId,
    x: f32,
    z: f32,
    models: u32,
    vet_level: u8,
    garrisoned_in: Option<u32>,
    role: SquadRole,
    display_name: String,
    criticals: [bool; 6],
    hp: f32,
    max_hp: f32,
    infantry_kills: u32,
    vehicle_kills: u32,
    upgrades: Vec<String>,
    has_quad_fifty: bool,
    slot_weapons: usize,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct TickSnap {
    squads: BTreeMap<SquadId, SquadSnap>,
    points: Vec<(PointId, Option<TeamId>)>,
    buildings: BTreeMap<u32, bool>,
    grenades: BTreeSet<u32>,
    visible: [BTreeSet<SquadId>; 2],
    dropped_weapons: BTreeSet<u32>,
}

/// Milestone 36 world state: the voice-trigger bookkeeping.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct M36State {
    /// Events raised by orders between ticks; they join the next tick's list.
    pending_voice: Vec<VoiceTriggerEvent>,
    snap: Option<TickSnap>,
    spotted_pairs: BTreeMap<(SquadId, SquadId), u64>,
    spotter_last: BTreeMap<SquadId, u64>,
    repairing: BTreeMap<SquadId, u64>,
    /// What each team saw at the end of the last tick: a sighting is new against this,
    /// so an enemy that came into view between ticks (an order, a spawn) still counts.
    seen_last_tick: Option<[BTreeSet<SquadId>; 2]>,
}

fn criticals_of(s: &Squad) -> [bool; 6] {
    [
        s.engine_damaged,
        s.engine_destroyed,
        s.main_gun_destroyed,
        s.optics_damaged,
        s.crew_shocked_ticks > 0,
        s.abandoned_vehicle,
    ]
}

const CRITICAL_ORDER: [VehicleCritical; 6] = [
    VehicleCritical::EngineDamaged,
    VehicleCritical::EngineDestroyed,
    VehicleCritical::MainGunDestroyed,
    VehicleCritical::OpticsDamaged,
    VehicleCritical::CrewShocked,
    VehicleCritical::Abandoned,
];

impl SimWorld {
    /// Record that `player_id` could not pay `(mp, mun, fuel)` or lacked population for an
    /// order; the shortfall becomes a [`VoiceTriggerEvent::ResourceDenied`] on the next tick.
    pub(crate) fn note_resource_denied(
        &mut self,
        player_id: PlayerId,
        mp: f32,
        mun: f32,
        fuel: f32,
        popcap_needed: u32,
    ) {
        let Some(p) = self.players.get(player_id as usize) else {
            return;
        };
        let r = &p.resources;
        let kind = if popcap_needed > 0 && p.popcap_used + popcap_needed > p.popcap_max {
            ResourceDeniedKind::Popcap
        } else if r.manpower < mp {
            ResourceDeniedKind::Manpower
        } else if r.munitions < mun {
            ResourceDeniedKind::Munitions
        } else if r.fuel < fuel {
            ResourceDeniedKind::Fuel
        } else {
            return;
        };
        self.m36
            .pending_voice
            .push(VoiceTriggerEvent::ResourceDenied {
                owner: player_id,
                kind,
            });
    }

    /// Whether `player_id` can pay; records a [`VoiceTriggerEvent::ResourceDenied`] if not.
    pub(crate) fn afford_or_deny(
        &mut self,
        player_id: PlayerId,
        mp: f32,
        mun: f32,
        fuel: f32,
        popcap_needed: u32,
    ) -> bool {
        let Some(p) = self.players.get(player_id as usize) else {
            return false;
        };
        let r = &p.resources;
        let ok = r.manpower >= mp
            && r.munitions >= mun
            && r.fuel >= fuel
            && (popcap_needed == 0 || p.popcap_used + popcap_needed <= p.popcap_max);
        if !ok {
            self.note_resource_denied(player_id, mp, mun, fuel, popcap_needed);
        }
        ok
    }

    fn m36_snapshot(&self) -> TickSnap {
        let mut snap = TickSnap::default();
        for (&id, s) in &self.squads {
            let max_hp = s.hp_per_model * s.max_models.max(1) as f32;
            let mut upgrades: Vec<String> = s.installed_upgrades.clone();
            upgrades.extend(s.squad_upgrades.iter().map(|u| format!("{u:?}")));
            upgrades.extend(s.commander_upgrades.iter().map(|u| format!("{u:?}")));
            if let Some(m) = self.m23.squads.get(&id) {
                upgrades.extend(m.installed_kit_upgrades.iter().cloned());
            }
            upgrades.sort();
            upgrades.dedup();
            snap.squads.insert(
                id,
                SquadSnap {
                    owner: s.owner,
                    team: s.team,
                    x: s.x,
                    z: s.z,
                    models: s.models,
                    vet_level: s.vet_level,
                    garrisoned_in: s.garrisoned_in,
                    role: s.role,
                    display_name: s.display_name.clone(),
                    criticals: criticals_of(s),
                    hp: s.total_hp(),
                    max_hp,
                    infantry_kills: s.infantry_kills,
                    vehicle_kills: s.vehicle_kills,
                    upgrades,
                    has_quad_fifty: s.has_quad_fifty,
                    slot_weapons: s.slot_weapons.len(),
                },
            );
        }
        snap.points = self.points.iter().map(|p| (p.id, p.owner_team)).collect();
        snap.buildings = self
            .buildings
            .iter()
            .map(|b| (b.id, b.is_complete()))
            .collect();
        snap.grenades = self.grenades.iter().map(|g| g.id).collect();
        snap.dropped_weapons = self.dropped_weapons.iter().map(|d| d.id).collect();
        for team in 0..2u8 {
            snap.visible[team as usize] = self
                .squads
                .values()
                .filter(|s| s.team != team && s.models > 0 && s.boarded_in.is_none())
                .filter(|s| self.is_squad_visible_to_team(s.id, team))
                .map(|s| s.id)
                .collect();
        }
        snap
    }

    /// Start of a tick: last tick's speech goes, orders' speech since then comes in, and
    /// the state the end-of-tick diff compares against is taken.
    pub(crate) fn m36_begin_tick(&mut self) {
        self.last_voice_events.clear();
        self.last_voice_events.append(&mut self.m36.pending_voice);
        self.m36.snap = Some(self.m36_snapshot());
    }

    /// End of a tick: every speech trigger the tick produced, in a fixed order.
    pub(crate) fn m36_end_tick(&mut self) {
        let Some(before) = self.m36.snap.take() else {
            return;
        };
        let after = self.m36_snapshot();
        let tick = self.tick;
        let mut out: Vec<VoiceTriggerEvent> = Vec::new();

        // Grenades thrown this tick.
        for g in &self.grenades {
            if before.grenades.contains(&g.id) || g.source_mortar {
                continue;
            }
            let thrown = matches!(
                g.payload,
                GrenadePayload::Blast
                    | GrenadePayload::Molotov
                    | GrenadePayload::SatchelCharge
                    | GrenadePayload::RifleGrenade
                    | GrenadePayload::BundleGrenade
                    | GrenadePayload::IncendiaryGrenade
            );
            if !thrown {
                continue;
            }
            for s in self.squads.values() {
                if s.team == g.owner_team || s.models == 0 {
                    continue;
                }
                if dist_sq(s.x, s.z, g.target_x, g.target_z)
                    <= GRENADE_WARNING_RADIUS_M * GRENADE_WARNING_RADIUS_M
                {
                    out.push(VoiceTriggerEvent::GrenadeIncoming {
                        team: s.team,
                        target_squad: s.id,
                        x: g.target_x,
                        z: g.target_z,
                        is_satchel: g.payload == GrenadePayload::SatchelCharge,
                    });
                }
            }
        }

        let recrewed: BTreeSet<SquadId> = self.last_recrewed_donor_ids.iter().copied().collect();
        // Losses and wipes; remember the wipes for the kill callouts.
        // Milestone 53 (BUG-084): the squads wiped out and the vehicles destroyed this
        // tick, the only victims the "enemy killed" line is spoken for.
        let mut wiped_now: Vec<(SquadId, TeamId, SquadRole, bool, f32, f32)> = Vec::new();
        for (&id, b) in &before.squads {
            let now = self.squads.get(&id);
            let models_now = now.map_or(0, |s| s.models);
            if models_now >= b.models || recrewed.contains(&id) {
                continue;
            }
            let hit = now.is_none_or(|s| s.last_damaged_tick.is_some_and(|t| t + 1 >= tick));
            let vehicle = b.role.is_vehicle();
            let crew_left = now.is_some_and(|s| s.abandoned_vehicle) && !b.criticals[5];
            if !hit || crew_left {
                continue;
            }
            if models_now == 0 {
                wiped_now.push((id, b.team, b.role, vehicle, b.x, b.z));
                out.push(VoiceTriggerEvent::SquadWiped {
                    team: b.team,
                    owner: b.owner,
                    display_name: b.display_name.clone(),
                    role: b.role,
                    x: b.x,
                    z: b.z,
                });
            } else if !vehicle {
                for _ in 0..(b.models - models_now) {
                    out.push(VoiceTriggerEvent::ModelLost {
                        squad_id: id,
                        team: b.team,
                        owner: b.owner,
                        x: b.x,
                        z: b.z,
                    });
                }
            }
        }

        for (&id, s) in &self.squads {
            let Some(b) = before.squads.get(&id) else {
                // A new squad that fields another army's weapon took it from the enemy.
                let own = self.players.get(s.owner as usize).map(|p| p.faction);
                if s.models > 0
                    && own.is_some_and(|f| f != s.origin_faction)
                    && s.role.is_team_weapon()
                {
                    out.push(VoiceTriggerEvent::WeaponCaptured {
                        squad_id: id,
                        owner: s.owner,
                        x: s.x,
                        z: s.z,
                    });
                }
                continue;
            };
            if s.models == 0 {
                continue;
            }
            if s.owner != b.owner {
                out.push(VoiceTriggerEvent::WeaponCaptured {
                    squad_id: id,
                    owner: s.owner,
                    x: s.x,
                    z: s.z,
                });
            }
            if s.vet_level > b.vet_level {
                out.push(VoiceTriggerEvent::VetGained {
                    squad_id: id,
                    team: s.team,
                    owner: s.owner,
                    level: s.vet_level,
                    x: s.x,
                    z: s.z,
                });
            }
            let snap_now = &after.squads[&id];
            for u in &snap_now.upgrades {
                if !b.upgrades.contains(u) {
                    out.push(VoiceTriggerEvent::UpgradeComplete {
                        squad_id: id,
                        owner: s.owner,
                        team: s.team,
                        upgrade_name: u.clone(),
                        x: s.x,
                        z: s.z,
                    });
                }
            }
            if s.has_quad_fifty && !b.has_quad_fifty {
                out.push(VoiceTriggerEvent::UpgradeComplete {
                    squad_id: id,
                    owner: s.owner,
                    team: s.team,
                    upgrade_name: "m5_halftrack_72k_aa_gun_package_mp".to_string(),
                    x: s.x,
                    z: s.z,
                });
            }
            let crit = criticals_of(s);
            for (k, kind) in CRITICAL_ORDER.iter().enumerate() {
                if crit[k] && !b.criticals[k] {
                    out.push(VoiceTriggerEvent::VehicleCritical {
                        squad_id: id,
                        owner: s.owner,
                        team: s.team,
                        critical: *kind,
                        x: s.x,
                        z: s.z,
                    });
                }
            }
            match (b.garrisoned_in, s.garrisoned_in) {
                (None, Some(_)) => out.push(VoiceTriggerEvent::GarrisonEnter {
                    squad_id: id,
                    owner: s.owner,
                    x: s.x,
                    z: s.z,
                }),
                (Some(_), None) => out.push(VoiceTriggerEvent::GarrisonExit {
                    squad_id: id,
                    owner: s.owner,
                    x: s.x,
                    z: s.z,
                }),
                _ => {}
            }
            // A weapon off the ground: a dropped weapon vanished and this squad holds one more.
            if s.slot_weapons.len() > b.slot_weapons
                && b.upgrades == snap_now.upgrades
                && before
                    .dropped_weapons
                    .iter()
                    .any(|d| !after.dropped_weapons.contains(d))
            {
                out.push(VoiceTriggerEvent::WeaponCaptured {
                    squad_id: id,
                    owner: s.owner,
                    x: s.x,
                    z: s.z,
                });
            }
            // Repairs: hull points rising on a damaged vehicle.
            if s.role.is_vehicle() {
                let hp = snap_now.hp;
                let max = snap_now.max_hp;
                if hp > b.hp + 1e-3 && b.hp < max - 1e-3 {
                    if !self.m36.repairing.contains_key(&id) {
                        out.push(VoiceTriggerEvent::RepairStarted {
                            squad_id: id,
                            owner: s.owner,
                            team: s.team,
                            x: s.x,
                            z: s.z,
                        });
                    }
                    if hp >= max - 1e-3 {
                        out.push(VoiceTriggerEvent::RepairComplete {
                            squad_id: id,
                            owner: s.owner,
                            team: s.team,
                            x: s.x,
                            z: s.z,
                        });
                    }
                }
            }
        }
        // Milestone 53 (BUG-084): "enemy killed" only for a whole squad wiped out or a
        // vehicle destroyed, credited to the squad that dealt the final blow
        // ([`crate::m53::SquadWipe`]), else to the nearest enemy squad whose kill count rose
        // this tick. A single soldier falling never speaks it.
        for &(victim_id, victim_team, role, vehicle, x, z) in &wiped_now {
            let credited = self
                .m53
                .wipes
                .iter()
                .find(|w| w.victim_id == victim_id)
                .and_then(|w| self.squads.get(&w.killer_id))
                .filter(|k| k.team != victim_team)
                .map(|k| (k.id, k.team));
            let killer = credited.or_else(|| {
                self.squads
                    .iter()
                    .filter(|(kid, k)| {
                        k.team != victim_team
                            && before.squads.get(kid).is_some_and(|b| {
                                k.infantry_kills > b.infantry_kills
                                    || k.vehicle_kills > b.vehicle_kills
                            })
                    })
                    .min_by(|a, b| {
                        dist_sq(a.1.x, a.1.z, x, z).total_cmp(&dist_sq(b.1.x, b.1.z, x, z))
                    })
                    .map(|(&kid, k)| (kid, k.team))
            });
            if let Some((killer_id, killer_team)) = killer {
                out.push(VoiceTriggerEvent::EnemyKilled {
                    killer_id,
                    killer_team,
                    victim_role: role,
                    victim_is_vehicle: vehicle,
                    x,
                    z,
                });
            }
        }

        // Repair bookkeeping (after the loop: it borrows the squads).
        let mut repairing = std::mem::take(&mut self.m36.repairing);
        for (&id, s) in &self.squads {
            let Some(b) = before.squads.get(&id) else {
                continue;
            };
            let now = &after.squads[&id];
            if s.role.is_vehicle() && now.hp > b.hp + 1e-3 && b.hp < now.max_hp - 1e-3 {
                if now.hp >= now.max_hp - 1e-3 {
                    repairing.remove(&id);
                } else {
                    repairing.insert(id, tick);
                }
            }
        }
        // A repair that stalls for 4 s is over without finishing.
        repairing.retain(|id, last| {
            self.squads.contains_key(id)
                && tick.saturating_sub(*last) <= 4 * crate::SIM_TICK_HZ as u64
        });
        self.m36.repairing = repairing;

        // Points captured.
        for (pid, owner) in &after.points {
            let was = before
                .points
                .iter()
                .find(|(p, _)| p == pid)
                .and_then(|(_, o)| *o);
            if let (Some(t), true) = (owner, *owner != was)
                && let Some(pt) = self.points.iter().find(|p| p.id == *pid)
            {
                out.push(VoiceTriggerEvent::CaptureComplete {
                    team: *t,
                    point_id: *pid,
                    x: pt.x,
                    z: pt.z,
                });
            }
        }
        // Buildings finished.
        for b in &self.buildings {
            let was = before.buildings.get(&b.id).copied();
            if b.is_complete() && was != Some(true) {
                out.push(VoiceTriggerEvent::BuildingComplete {
                    owner: b.owner,
                    team: b.team,
                    kind: b.kind,
                    x: b.x,
                    z: b.z,
                });
            }
        }
        // Sightings: enemies a team sees now and did not a tick ago, called by the nearest
        // friendly squad that sees them.
        let seen_before = self
            .m36
            .seen_last_tick
            .take()
            .unwrap_or_else(|| before.visible.clone());
        for team in 0..2u8 {
            for &tid in after.visible[team as usize].difference(&seen_before[team as usize]) {
                let Some(t) = self.squads.get(&tid) else {
                    continue;
                };
                let spotter = self
                    .squads
                    .values()
                    .filter(|s| s.team == team && s.models > 0 && s.boarded_in.is_none())
                    .filter(|s| dist_sq(s.x, s.z, t.x, t.z) <= s.vision_radius * s.vision_radius)
                    .min_by(|a, b| {
                        dist_sq(a.x, a.z, t.x, t.z).total_cmp(&dist_sq(b.x, b.z, t.x, t.z))
                    });
                let Some(spotter) = spotter else { continue };
                let pair_ok = self
                    .m36
                    .spotted_pairs
                    .get(&(spotter.id, tid))
                    .is_none_or(|&last| tick.saturating_sub(last) >= SPOTTED_PAIR_COOLDOWN_TICKS);
                let spotter_ok = self.m36.spotter_last.get(&spotter.id).is_none_or(|&last| {
                    tick.saturating_sub(last) >= SPOTTED_SPOTTER_COOLDOWN_TICKS
                });
                if !pair_ok || !spotter_ok {
                    continue;
                }
                out.push(VoiceTriggerEvent::EnemySpotted {
                    spotter_id: spotter.id,
                    spotter_team: team,
                    target_role: t.role,
                    target_is_heavy: t.role.is_vehicle() && t.hp_per_model >= HEAVY_TARGET_HP,
                    x: t.x,
                    z: t.z,
                });
                let sid = spotter.id;
                self.m36.spotted_pairs.insert((sid, tid), tick);
                self.m36.spotter_last.insert(sid, tick);
            }
        }
        // Forget sightings older than the pair cooldown and squads that are gone.
        let squads = &self.squads;
        self.m36.spotted_pairs.retain(|(s, t), last| {
            tick.saturating_sub(*last) < SPOTTED_PAIR_COOLDOWN_TICKS
                && squads.contains_key(s)
                && squads.contains_key(t)
        });
        self.m36.spotter_last.retain(|s, last| {
            tick.saturating_sub(*last) < SPOTTED_PAIR_COOLDOWN_TICKS && squads.contains_key(s)
        });
        self.m36.seen_last_tick = Some(after.visible.clone());

        self.last_voice_events.extend(out);
    }
}

// ---------------------------------------------------------------------------------------
// Secondary weapon fire
// ---------------------------------------------------------------------------------------

/// The damage row `step_combat` applies after every shot is resolved.
pub(crate) type DamageEvent = (
    SquadId,
    SquadId,
    f32,
    f32,
    f32,
    DamageSource,
    Vec<f32>,
    bool,
    Option<usize>,
);

/// Tests and scripts silence every secondary by parking the legacy coax cooldown this high.
pub const SECONDARY_SILENCED_SECS: f32 = 100.0;

impl SimWorld {
    /// Fire each fitted live secondary weapon of `attacker_id` that is ready, at the
    /// nearest visible enemy inside its range and arc. `false` when the squad has no live
    /// secondaries (the legacy generic coax profile then runs).
    pub(crate) fn fire_live_secondaries(
        &mut self,
        attacker_id: SquadId,
        shots: &mut Vec<ShotEvent>,
        damage_events: &mut Vec<DamageEvent>,
        blasts: &mut Vec<crate::m69::CannonBlast>,
        flame_heat: &mut Vec<(u32, f32, DamageSource)>,
    ) -> bool {
        let Some(a) = self.squads.get(&attacker_id) else {
            return false;
        };
        if a.secondary_weapons.is_empty() {
            return false;
        }
        if a.coax_mg_cd >= SECONDARY_SILENCED_SECS
            || a.hold_fire
            || a.abandoned_vehicle
            || a.crew_shocked_ticks > 0
            || a.secondaries_disarmed()
            || a.models == 0
            || a.retreating && !a.role.is_vehicle()
        {
            return true;
        }
        let tank = a.clone();
        let vet = tank.vet_mods();
        let mut fired_any = false;
        for i in 0..tank.secondary_weapons.len() {
            let sw = &tank.secondary_weapons[i];
            if !tank.secondary_fitted(sw) {
                continue;
            }
            // Tick this weapon's cycle.
            let ready = {
                let Some(m) = self.squads.get_mut(&attacker_id) else {
                    return true;
                };
                let w = &mut m.secondary_weapons[i];
                w.cooldown_secs = (w.cooldown_secs - crate::SIM_DT).max(0.0);
                w.cooldown_secs <= 0.0
            };
            if !ready {
                continue;
            }
            let range = sw.weapon.range_far.max(1.0);
            let small_arms = sw.is_small_arms();
            let mut best: Option<(SquadId, f32)> = None;
            for t in self.squads.values() {
                if t.team == tank.team
                    || t.models == 0
                    || t.boarded_in.is_some()
                    || t.abandoned_vehicle
                {
                    continue;
                }
                if small_arms && t.role.is_vehicle() && t.armor_front > sw.weapon.pen_near * 4.0 {
                    continue;
                }
                let d2 = dist_sq(tank.x, tank.z, t.x, t.z);
                if d2 > range * range || best.is_some_and(|(_, bd)| d2 >= bd) {
                    continue;
                }
                let yaw = (t.x - tank.x).atan2(t.z - tank.z);
                if !sw.mount.in_arc(tank.facing_yaw, tank.turret_yaw, yaw) {
                    continue;
                }
                if !self.is_squad_visible_to_team(t.id, tank.team)
                    || self.line_blocked_by_smoke(tank.x, tank.z, t.x, t.z)
                    || self.hedgerow_blocks_los(tank.x, tank.z, t.x, t.z)
                {
                    continue;
                }
                best = Some((t.id, d2));
            }
            let Some((tid, d2)) = best else {
                continue;
            };
            let dist = d2.sqrt();
            let w = &sw.weapon;
            let target = &self.squads[&tid];
            let (cover, negative) = self.effective_cover_against(target, tank.x, tank.z);
            let row = match cover {
                CoverLevel::Heavy => w.cover_table.heavy,
                CoverLevel::Light => w.cover_table.light,
                CoverLevel::Open if negative => w.cover_table.negative,
                CoverLevel::Open => crate::stats::CoverMods::new(1.0, 1.0, 1.0),
            };
            let row = if target.garrisoned_in.is_some() {
                w.cover_table.garrison
            } else {
                row
            };
            let moving = tank.cur_speed > 0.2;
            let move_mult = if moving {
                w.moving_acc_mult.max(0.05)
            } else {
                1.0
            };
            let target_vehicle = target.role.is_vehicle();
            // Milestone 69 (BUG-279): what the target does counts against a hull, coaxial or
            // pintle gun as it does against every other weapon: a retreating, suppressed,
            // pinned or veteran squad is harder to hit. These guns used to ignore it all, so
            // a tank's machine guns cut down retreating and pinned squads at full accuracy.
            let (recv_acc, recv_dmg) = crate::m69::received_fire_mods(target, w);
            let acc = (w.interp_accuracy(dist)
                * target.target_size
                * row.accuracy_multiplier
                * move_mult
                * vet.accuracy_mult
                * recv_acc)
                .max(0.0);
            // Milestone 72 (BUG-347): the same armor the primary weapon meets, with the rear
            // plate from behind and the target's veterancy.
            let from_behind = target_vehicle
                && crate::is_rear_armor_hit(tank.x, tank.z, target.x, target.z, target.facing_yaw);
            let armor = target.vet_mods().armor(if from_behind {
                target.armor_rear
            } else {
                target.armor_front
            });
            let (tx, tz, garrisoned) = (target.x, target.z, target.garrisoned_in);
            // Milestone 72 (BUG-347): a secondary that fires a shell or grenade bursts where
            // it lands (Crocodile 75 mm, Sturmtiger close-defence grenades, crew grenades);
            // it used to hurt only the one soldier it hit, and nothing on a miss.
            let flame = crate::m56::flame_named(&sw.weapon_stem);
            let bursts = w.aoe_radius > 0.0 && !flame && garrisoned.is_none();
            let splash_damage = w.damage
                * if target_vehicle {
                    1.0
                } else {
                    w.infantry_dmg_mult
                };
            let aimed_at = if bursts && !target_vehicle {
                let target = target.clone();
                let roll = self.next_rand_f32();
                crate::model_world_pos(
                    &target,
                    crate::focused_hit_model_index(&target.model_hps, roll),
                )
            } else {
                (tx, tz)
            };
            let rounds = w.rounds_in_burst(dist, moving);
            let mut total = 0.0f32;
            let mut hits = Vec::new();
            let mut any_hit = false;
            let mut any_pen = false;
            for round in 0..rounds {
                let hit = self.next_rand_f32() <= acc;
                let mut dealt = 0.0;
                if hit {
                    any_hit = true;
                    let pen = w.interp_penetration(dist) * vet.penetration_mult;
                    let full = w.damage * row.damage_multiplier * vet.damage_mult * recv_dmg;
                    dealt = if crate::shot_penetrates(
                        self.next_rand_f32(),
                        crate::penetration_ratio(pen, armor),
                    ) {
                        any_pen = true;
                        full
                    } else {
                        crate::deflection_chip_damage(full, w.deflection_damage_multiplier)
                    };
                }
                // A round that strikes armor spends itself there; one that strikes a man
                // bursts on him unless its blast is under a metre (an AP round).
                let spent = hit && (target_vehicle || w.aoe_radius < 1.0);
                if bursts && !spent {
                    let (x, z) = if hit {
                        aimed_at
                    } else {
                        let (lat, depth) = (self.next_rand_f32(), self.next_rand_f32());
                        w.scatter_point(tank.x, tank.z, aimed_at.0, aimed_at.1, lat, depth)
                            .unwrap_or((
                                aimed_at.0 + (lat - 0.5) * 6.0,
                                aimed_at.1 + (depth - 0.5) * 6.0,
                            ))
                    };
                    blasts.push(crate::m69::CannonBlast {
                        x,
                        z,
                        radius: w.aoe_radius,
                        damage: splash_damage,
                        structure: splash_damage * crate::GARRISON_EXPLOSIVE_MULT,
                        source: DamageSource::from_squad(&tank),
                        direct: hit.then_some((tid, dealt)),
                        suppresses: round == 0,
                        gun: Some(Box::new(w.clone())),
                    });
                } else if dealt > 0.0 {
                    total += dealt;
                    hits.push(dealt);
                }
            }
            let shot_idx = shots.len();
            shots.push(ShotEvent {
                from: (tank.x, tank.z),
                to: (tx, tz),
                team: tank.team,
                is_cannon: w.is_cannon,
                hit: any_hit,
                penetrated: any_pen,
                is_sniper: false,
                sniper_kill: false,
                weapon_stem: WeaponStem::new(&sw.weapon_stem),
            });
            fired_any = true;
            // A rocket or rifle grenade spends itself on the wall; bullets chip at wood only.
            let structural = match garrisoned {
                Some(bid) if w.is_cannon || w.aoe_radius > 0.0 => {
                    total.min(self.house_panels(bid).panel_health)
                }
                // Flame washes the house whether or not it finds a soldier (BUG-168, BUG-347).
                Some(bid) if flame => {
                    let on_house = self.m60_flame_volley_on_house(attacker_id, bid);
                    flame_heat.push((bid, on_house, DamageSource::from_squad(&tank)));
                    self.flame_on_house(bid, on_house)
                }
                house => self.small_arms_on_house(house, w.damage, total),
            };
            let supp = if target_vehicle {
                0.0
            } else {
                let add = tank
                    .upgrade_mods
                    .as_ref()
                    .map_or(0.0, |m| m.live.secondary_suppression_add);
                let per_round = (w.suppression_per_shot + add)
                    * vet.suppression_mult
                    * row.suppression_multiplier;
                // Milestone 72 (BUG-378): a yellow squad takes half of each further round
                // and a red one a tenth, as from every other gun. A tank's machine guns used
                // to lay it all and kept a squad pinned for good.
                crate::m52_suppression::burst_suppression_on(
                    &self.squads[&tid],
                    w,
                    per_round,
                    rounds,
                )
            };
            if total > 0.0 || supp > 0.0 || structural > 0.0 {
                damage_events.push((
                    attacker_id,
                    tid,
                    total,
                    supp,
                    structural,
                    DamageSource::from_squad(&tank),
                    if target_vehicle { Vec::new() } else { hits },
                    false,
                    Some(shot_idx),
                ));
            }
            // Next cycle: burst + cooldown; the shot that empties the magazine reloads
            // instead of cooling down (Milestone 48: it added both, so a single-shot
            // secondary cannon such as the Crocodile's 75 mm waited out two reloads, and a
            // fresh gun reloaded after its first burst).
            if let Some(m) = self.squads.get_mut(&attacker_id) {
                let mw = &mut m.secondary_weapons[i];
                mw.cooldown_secs = crate::m48::next_secondary_cycle(
                    w,
                    &mut mw.mag_remaining,
                    dist,
                    moving,
                    vet.cooldown_mult,
                    vet.reload_mult,
                );
            }
        }
        if fired_any && let Some(m) = self.squads.get_mut(&attacker_id) {
            m.firing_reveal_ticks = crate::FIRING_REVEAL_TICKS;
            m.last_combat_tick = Some(self.tick);
        }
        true
    }
}
