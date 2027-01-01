//! Coaxial, hull and pintle guns read from the archive and fired live.
//!
//! * secondaries: `ebps combat_ext.hardpoints` (every named weapon outside the modeled
//!   hardpoint) and the squad's upgrades whose `slot_item_add` puts a weapon on a vehicle
//!   hardpoint (`slot_item_bag.hardpoint` > 0, the pintle MGs);
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use poz2_rgd::{RgdTable, RgdValue};
use poz2_vfs::Vfs;
use serde::{Deserialize, Serialize};
use crate::behavioral_parity::AimedAt;
use crate::{dist_sq, wrap_angle, CoverLevel, DamageSource, ShotEvent, SimWorld, SquadId};
use crate::combat::burst_fire::{BurstLoad, BurstRound, BurstStream};
use crate::combat::weapon_stem::WeaponStem;
use crate::squads::squad_visual_states::{
    spawn_upgrade_stems, upgrade_root, walk_animator_states, AnimatorState, PintleVisualKind,
};
use crate::stats::{patch_weapon_from_rgd, read_rgd, RgdPathIndex, WeaponStats};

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
            Self::Coaxial => crate::vehicles::vehicle_facing::COAX_MG_HALF_ARC_RAD,
            Self::Hull => crate::vehicles::vehicle_facing::HULL_MG_HALF_ARC_RAD,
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
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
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
    /// The hardpoint it hangs on (retail `parent_hardpoint`, from 1): it turns with that gun.
    /// `None` when it sits on the hull itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<u8>,
    /// Where this gun last laid, off the hull's nose (rad). Set only while another gun hangs
    /// on it (the Crocodile's 75 mm turret carries its coaxial machine gun).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub laid_yaw: Option<f32>,
    /// Retail `weapon_table/origin` (m): where it sits, `[left, up, ahead]` of the vehicle's
    /// middle. `None` when its hardpoint was not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<[f32; 3]>,
    /// Retail `weapon_table/heading` as a yaw (rad, to the left): where it rests, off what it
    /// hangs on. Half a turn for a rear machine gun, a quarter for the Churchill's side guns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading: Option<f32>,
    /// When the crew may use it at all.
    #[serde(default, skip_serializing_if = "GunUnlock::is_always")]
    pub unlock: GunUnlock,
}

/// Retail turns some factory-fitted guns off (`action_apply_ext` `enable_weapon_modifier` -1)
/// until a veterancy rank turns them on again: the Comet's and the Pershing's grenades, the
/// Churchill's hull defence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GunUnlock {
    #[default]
    Always,
    /// From this veterancy rank on.
    Rank(u8),
    /// No rank brings it; only an ability does (the Sturmtiger's close range grenades).
    Never,
}

impl GunUnlock {
    fn is_always(&self) -> bool {
        *self == Self::Always
    }

    /// Whether a crew of veterancy rank `vet` has it.
    pub fn open_at(self, vet: u8) -> bool {
        match self {
            Self::Always => true,
            Self::Rank(r) => vet >= r,
            Self::Never => false,
        }
    }
}

/// Every `enable_weapon_modifier` value on `hardpoint` an action applies under `t`, added up.
/// What a `requirement_action` holds applies only now and then, and is left out.
fn weapon_switch(t: &RgdTable, hardpoint: u8) -> f32 {
    let name = t.get("$REF").and_then(RgdValue::as_str).unwrap_or("");
    if name.ends_with("requirement_action.lua") {
        return 0.0;
    }
    if name.ends_with("\\enable_weapon_modifier.lua") {
        let at = t.get("target_type_name").and_then(RgdValue::as_str);
        return if at == Some(format!("hardpoint_{hardpoint:02}").as_str()) {
            t.get("value").and_then(RgdValue::as_f32).unwrap_or(0.0)
        } else {
            0.0
        };
    }
    t.entries
        .iter()
        .filter_map(|e| e.value.as_table())
        .map(|sub| weapon_switch(sub, hardpoint))
        .sum()
}

/// When a squad may use the stock gun on `hardpoint` of its body `ebps`.
pub(crate) fn read_gun_unlock(ebps: &RgdTable, sbps: &RgdTable, hardpoint: u8) -> GunUnlock {
    let off = ebps
        .get_path(&["action_apply_ext", "actions"])
        .and_then(RgdValue::as_table)
        .is_some_and(|t| weapon_switch(t, hardpoint) < 0.0);
    if !off {
        return GunUnlock::Always;
    }
    let ladder = sbps
        .get_path(&["squad_veterancy_ext", "race_list"])
        .and_then(RgdValue::as_table)
        .into_iter()
        .flat_map(|list| &list.entries)
        .filter_map(|e| {
            let ranks = e.value.as_table()?.get_path(&["info", "veterancy_rank_info"])?;
            Some(ranks.as_table()?.get_all("veterancy_rank").collect::<Vec<_>>())
        })
        // The ladder with the most ranks is the one in use (`parse_squad_veterancy_on`).
        .fold(Vec::new(), |best, now| if now.len() > best.len() { now } else { best });
    ladder
        .iter()
        .position(|r| r.as_table().is_some_and(|t| weapon_switch(t, hardpoint) > 0.0))
        .map_or(GunUnlock::Never, |i| GunUnlock::Rank(u8::try_from(i + 1).unwrap_or(u8::MAX)))
}

/// Where a gun sits and points, out of its hardpoint.
#[derive(Debug, Clone, Copy, Default)]
struct Seat {
    parent: Option<u8>,
    origin: Option<[f32; 3]>,
    heading: Option<f32>,
}

impl Seat {
    fn read(ebps: &RgdTable, hardpoint: u8) -> Self {
        let parent = retail_parent_hardpoint(ebps, hardpoint);
        // Headings are in the vehicle's frame: take off the one of what it hangs on.
        let rest = |hp: u8| retail_heading_yaw(ebps, hp);
        Self {
            parent,
            origin: retail_mount_vector(ebps, hardpoint, "origin"),
            heading: rest(hardpoint).map(|yaw| wrap_angle(yaw - parent.and_then(rest).unwrap_or(0.0))),
        }
    }

    fn fit(self, sw: VehicleSecondaryWeapon) -> VehicleSecondaryWeapon {
        VehicleSecondaryWeapon {
            parent: self.parent,
            origin: self.origin,
            heading: self.heading,
            ..sw
        }
    }
}

/// The first weapon entry of hardpoint `hardpoint` (from 1) of an entity.
fn hardpoint_weapon(ebps: &RgdTable, hardpoint: u8) -> Option<&RgdTable> {
    ebps.get_path(&["combat_ext", "hardpoints"])?
        .as_table()?
        .entries
        .get(usize::from(hardpoint).checked_sub(1)?)?
        .value
        .as_table()?
        .get("weapon_table")?
        .as_table()?
        .entries
        .iter()
        .find_map(|e| e.value.as_table())
}

/// A retail `x / y / z` vector of a mount as `[left, up, ahead]`: `x` runs to the right in the
/// file and the world loads mirrored (`poz2_art::MODEL_REFLECTION`).
fn retail_mount_vector(ebps: &RgdTable, hardpoint: u8, key: &str) -> Option<[f32; 3]> {
    let v = hardpoint_weapon(ebps, hardpoint)?.get(key)?.as_table()?;
    let num = |k: &str| v.get(k).and_then(RgdValue::as_f32).filter(|n| n.is_finite());
    Some([-num("x")?, num("y")?, num("z")?])
}

/// The yaw (rad, to the left) a mount's `heading` points, whatever the vector's length.
pub(crate) fn retail_heading_yaw(ebps: &RgdTable, hardpoint: u8) -> Option<f32> {
    let [left, _, ahead] = retail_mount_vector(ebps, hardpoint, "heading")?;
    (left.abs() + ahead.abs() > 1e-3).then(|| left.patan2(ahead))
}

impl crate::Squad {
    /// Retail `combat_ext/hardpoints` index (from 1) of the squad's main gun.
    pub fn main_hardpoint(&self) -> u8 {
        self.retail_visuals.main_hardpoint.unwrap_or(1)
    }

    /// The hardpoint a shot of the main weapon (`None`) or of handheld slot weapon `slot`
    /// leaves from. A soldier's slot weapon has none of its own; a vehicle's (the Universal
    /// Carrier's Vickers K) is its second gun.
    pub fn slot_hardpoint(&self, slot: Option<usize>) -> Option<u8> {
        match slot {
            None => Some(self.main_hardpoint()),
            Some(_) => self.role.is_vehicle().then(|| self.main_hardpoint() + 1),
        }
    }

    /// Whether secondary `sw` can lay on a target at world yaw `yaw`.
    pub fn secondary_bears(&self, sw: &VehicleSecondaryWeapon, yaw: f32) -> bool {
        match self.secondary_parent_yaw(sw) {
            Some(parent) => sw.in_arc_on(parent, yaw),
            None => sw.in_arc(self.facing_yaw, self.turret_yaw, yaw),
        }
    }

    /// The yaw of what secondary `sw` hangs on: the turret, or another secondary's gun.
    /// `None` when it hangs on the hull (or its parent is not known).
    fn secondary_parent_yaw(&self, sw: &VehicleSecondaryWeapon) -> Option<f32> {
        let parent = sw.parent?;
        if parent == self.main_hardpoint() {
            return Some(self.turret_yaw);
        }
        let gun = self.secondary_weapons.iter().find(|g| g.hardpoint == parent)?;
        Some(self.facing_yaw + gun.laid_yaw.unwrap_or(0.0))
    }
}

/// Retail `parent_hardpoint` of hardpoint `hardpoint` (from 1) of an entity.
fn retail_parent_hardpoint(ebps: &RgdTable, hardpoint: u8) -> Option<u8> {
    let list = ebps
        .get_path(&["combat_ext", "hardpoints"])
        .and_then(RgdValue::as_table)?;
    let parent = list
        .entries
        .get(usize::from(hardpoint).checked_sub(1)?)?
        .value
        .as_table()?
        .get("parent_hardpoint")
        .and_then(RgdValue::as_f32)?;
    (parent >= 1.0).then(|| parent.round() as u8)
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
            // It hangs on the hull: the Flammpanzerwagen's left projector does not follow the
            // right one.
            -1,
            primary_hp,
            None,
        ) {
            out.push(Seat::read(ebps_root, *hp_num).fit(sw));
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
            out.push(Seat::read(ebps_root, hp_num).fit(sw));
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
        ..Default::default()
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
    ebps_root: Option<&RgdTable>,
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
    for sw in &mut weapons {
        let seat = ebps_root.map_or_else(Seat::default, |e| Seat::read(e, sw.hardpoint));
        (sw.parent, sw.origin, sw.heading) = (seat.parent, seat.origin, seat.heading);
    }
    Some(UpgradeVisualsAndWeapons {
        weapons,
        states,
        pintle,
    })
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
    /// The hardpoint of squad `id` that mounts weapon `stem`: its main gun or a secondary.
    /// `None` for an ability's own round that no hardpoint lists.
    pub(crate) fn hardpoint_of(&self, id: SquadId, stem: &str) -> Option<u8> {
        let sq = self.squads.get(&id)?;
        if sq.weapon.weapon_stem.eq_ignore_ascii_case(stem) {
            return Some(sq.main_hardpoint());
        }
        sq.secondary_weapons
            .iter()
            .find(|g| g.weapon_stem.eq_ignore_ascii_case(stem))
            .map(|g| g.hardpoint)
    }

    /// Fire each fitted live secondary weapon of `attacker_id` that is ready, at the
    /// nearest visible enemy inside its range and arc. `false` when the squad has no live
    /// secondaries (the legacy generic coax profile then runs).
    #[allow(
        clippy::too_many_arguments,
        reason = "the lists `step_combat` collects its shots, bursts and damage in"
    )]
    pub(crate) fn fire_live_secondaries(
        &mut self,
        attacker_id: SquadId,
        shots: &mut Vec<ShotEvent>,
        damage_events: &mut Vec<DamageEvent>,
        blasts: &mut Vec<crate::combat::structure_guns::CannonBlast>,
        flame_heat: &mut Vec<(u32, f32, DamageSource)>,
        burst_rows: &mut Vec<BurstRound>,
        new_bursts: &mut Vec<BurstStream>,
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
            || self.others_hold_fire(a)
            || a.models == 0
            || a.retreating && !a.role.is_vehicle()
        {
            return true;
        }
        let tank = a.clone();
        let vet = tank.vet_mods();
        let vehicles_only = tank.prioritize_vehicles && tank.supports_prioritize_vehicles();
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
            // Whether another gun turns with this one: it then lays while it loads, and on what
            // it does not shoot at, or the machine gun beside a silent cannon would look where
            // the cannon fired last.
            let carries = tank
                .secondary_weapons
                .iter()
                .any(|g| g.parent == Some(sw.hardpoint) && g.hardpoint != sw.hardpoint);
            if !ready && !carries {
                continue;
            }
            let range = sw.weapon.range_far.max(1.0);
            let small_arms = sw.is_small_arms();
            let mut best: Option<(SquadId, f32)> = None;
            // The nearest one it only looks at: `(distance squared, yaw)`.
            let mut watched: Option<(f32, f32)> = None;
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
                // The Crocodile's 75 mm sits beside its flamethrower: Prioritize Vehicles is
                // about the cannon wherever it is mounted.
                let spared = vehicles_only && sw.weapon.is_cannon && !t.role.is_vehicle();
                let d2 = dist_sq(tank.x, tank.z, t.x, t.z);
                let nearest = if spared { watched.map(|w| w.0) } else { best.map(|b| b.1) };
                if d2 > range * range || nearest.is_some_and(|bd| d2 >= bd) {
                    continue;
                }
                let yaw = (t.x - tank.x).patan2(t.z - tank.z);
                if !tank.secondary_bears(sw, yaw) {
                    continue;
                }
                if !self.is_squad_visible_to_team(t.id, tank.team)
                    || self.line_blocked_by_smoke(tank.x, tank.z, t.x, t.z)
                    || self.direct_fire_line_blocked(tank.x, tank.z, t)
                    || sw.weapon.is_cannon
                        && !sw.weapon.handling.is_some_and(|h| h.piercing)
                        && self.wall_between((tank.x, tank.z), None, (t.x, t.z), AimedAt::squad(t)).is_some()
                {
                    continue;
                }
                if spared {
                    watched = Some((d2, yaw));
                } else {
                    best = Some((t.id, d2));
                }
            }
            // A turret that carries another gun (the Crocodile's 75 mm) comes round at its own
            // traverse, loading or not, and fires once it bears.
            let mut bears = true;
            if carries {
                let yaw = best
                    .and_then(|(id, _)| self.squads.get(&id))
                    .map(|t| (t.x - tank.x).patan2(t.z - tank.z))
                    .or(watched.map(|w| w.1));
                if let Some(yaw) = yaw
                    && let Some(m) = self.squads.get_mut(&attacker_id)
                {
                    let gun = &mut m.secondary_weapons[i];
                    let want = wrap_angle(yaw - tank.facing_yaw);
                    let rate = sw.weapon.traverse_deg_per_sec.to_radians();
                    let laid = gun.laid_yaw.unwrap_or(0.0);
                    let now = if rate > 0.0 {
                        crate::vehicles::vehicle_facing::turn_toward(laid, want, rate)
                    } else {
                        want
                    };
                    gun.laid_yaw = Some(now);
                    bears = wrap_angle(want - now).abs() <= crate::vehicles::vehicle_facing::casemate_fire_cone_rad();
                }
            }
            let Some((tid, d2)) = best.filter(|_| ready && bears) else {
                continue;
            };
            let dist = d2.sqrt();
            let w = &sw.weapon;
            let target = &self.squads[&tid];
            let (cover, negative) = self.cover_against_shot(target, tank.x, tank.z, w.point_blank);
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
            let (recv_acc, recv_dmg) = crate::combat::structure_guns::received_fire_mods(target, w);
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
            let flame = crate::combat::flamethrowers::flame_named(&sw.weapon_stem);
            let bursts = w.aoe_radius > 0.0 && !flame && garrisoned.is_none();
            // A flame projector's jet hurts whoever stands where its rounds come down.
            let jet = crate::combat::flamethrowers::jet_splashes(w);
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
            let burst_salt = 0xb125_7100 ^ u32::from(sw.hardpoint);
            let rounds = w.rounds_this_burst(dist, moving, crate::det_roll(self.tick, tank.id, burst_salt));
            // A machine gun's rounds land over its burst ([`BurstLoad`]).
            let burst_secs = w.burst_secs(dist, moving);
            let streams = !w.is_cannon
                && !flame
                && !bursts
                && rounds > 1
                && crate::combat::burst_fire::burst_ticks(burst_secs) > 1;
            let opening = if streams {
                let ticks = crate::combat::burst_fire::burst_ticks(burst_secs);
                crate::combat::burst_fire::burst_share(rounds, ticks, 0)
            } else {
                rounds
            };
            let mut later_hits: Vec<(u32, f32)> = Vec::new();
            let mut total = 0.0f32;
            let mut hits = Vec::new();
            let mut any_hit = false;
            let mut any_pen = false;
            let mut jet_rounds = Vec::new();
            for round in 0..rounds {
                let hit = self.next_rand_f32() <= acc;
                if jet {
                    any_hit |= hit;
                    jet_rounds.push(hit);
                    continue;
                }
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
                    blasts.push(crate::combat::structure_guns::CannonBlast {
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
                } else if dealt > 0.0 && round >= opening {
                    later_hits.push((round, dealt));
                } else if dealt > 0.0 {
                    total += dealt;
                    hits.push(dealt);
                }
            }
            if jet {
                let target = self.squads[&tid].clone();
                let secs = w.burst_secs(dist, moving);
                self.open_flame_burst(&tank, &target, secs, &jet_rounds, false, Some(sw.hardpoint));
            }
            let shot_idx = shots.len();
            let mut opened: Option<BurstStream> = None;
            // A machine gun's burst streams its rounds over its retail duration, one shot
            // event a tick like a soldier's: a tank's 3 s coaxial burst was one flash.
            if !w.is_cannon && !flame && !bursts {
                let (first, stream) = BurstStream::open(
                    attacker_id,
                    0,
                    None,
                    tid,
                    tank.team,
                    WeaponStem::new(&sw.weapon_stem),
                    rounds,
                    burst_secs,
                    Some(sw.hardpoint),
                );
                burst_rows.push(BurstRound {
                    shot_index: shot_idx,
                    squad_id: attacker_id,
                    model_index: 0,
                    rounds: first,
                    rounds_in_burst: stream.as_ref().map_or(first, |b| b.rounds_in_burst),
                    follow_up: false,
                });
                opened = stream;
            }
            shots.push(ShotEvent {
                shooter_id: Some(attacker_id),
                hardpoint: Some(sw.hardpoint),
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
            let add = tank
                .upgrade_mods
                .as_ref()
                .map_or(0.0, |m| m.live.secondary_suppression_add);
            let supp_round = (w.suppression_per_shot + add) * vet.suppression_mult;
            let supp = if target_vehicle {
                0.0
            } else {
                let per_round = supp_round * row.suppression_multiplier;
                // Milestone 72 (BUG-378): a yellow squad takes half of each further round
                // and a red one a tenth, as from every other gun. A tank's machine guns used
                // to lay it all and kept a squad pinned for good.
                crate::combat::suppression::burst_suppression_on(
                    &self.squads[&tid],
                    w,
                    per_round,
                    opening,
                )
            };
            new_bursts.extend(opened.map(|b| BurstStream {
                load: BurstLoad {
                    hits: later_hits,
                    suppression: supp_round,
                    merged_mult: 1.0,
                    scattered: true,
                    ..BurstLoad::default()
                },
                ..b
            }));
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
            // The M15A1's .50 cals suppress beside their target like any machine gun (issue
            // #78). Ordinary coaxial and hull guns author no suppression at all.
            let burst = crate::combat::suppression::SuppressionBurst {
                weapon: w,
                per_round: supp_round,
                rounds: opening,
                team: tank.team,
                from: (tank.x, tank.z),
            };
            for (near_id, near_supp) in self.nearby_suppression(&burst, (tx, tz), &[tid]) {
                damage_events.push((
                    attacker_id,
                    near_id,
                    0.0,
                    near_supp,
                    0.0,
                    DamageSource::from_squad(&tank),
                    Vec::new(),
                    false,
                    None,
                ));
            }
            // Next cycle: burst + cooldown; the shot that empties the magazine reloads
            // instead of cooling down (Milestone 48: it added both, so a single-shot
            // secondary cannon such as the Crocodile's 75 mm waited out two reloads, and a
            // fresh gun reloaded after its first burst).
            if let Some(m) = self.squads.get_mut(&attacker_id) {
                let mw = &mut m.secondary_weapons[i];
                mw.cooldown_secs = crate::combat::weapon_cycle::next_secondary_cycle(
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
