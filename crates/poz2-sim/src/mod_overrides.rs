//! Applies native mod packs ([`poz2_vfs::NativeModPack`]) to an [`ArmyStatsDb`] when a match
//! is created.
//!
//! Packs apply in the load order the caller gives, so a later pack builds on an earlier one:
//! `"+10%"` in the second pack is ten percent on top of the first. Inside one pack the order
//! of files and entries has no meaning. The steps are always weapons, existing squads, new
//! squads, commander abilities, custom factions, and naming one thing twice in a pack is an
//! error. All arithmetic is plain IEEE `f64` rounded once to the stored type, the same on
//! every platform.
//!
//! Applying is all or nothing: any error leaves the database as it was. A misspelt field, an
//! unknown id or a value out of range is an error that names the pack, the file and the
//! entry; nothing is skipped in silence.
//!
//! Apply packs after `ArmyStatsDb::load_from_vfs` and `ArmyStatsDb::apply_tuning_patch`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use poz2_vfs::mod_manifest::check_mod_id;
use poz2_vfs::{AppliedMod, ModPackKind, NativeModPack, mod_set_hash};
use serde::{Deserialize, Deserializer, Serialize, de};

use crate::custom_factions::{
    COMMANDER_SLOTS, CustomFactionDef, CustomFactionRegistry, CustomFactionSpec, CustomRosterEntry,
    building_from_code, hq_blueprint,
};
use crate::doctrine::{DoctrineAbility, DoctrineEffect, sbps_stem};
use crate::stats::{UnitBlueprintStats, WeaponStats};
use crate::{
    ArmyStatsDb, CommanderAbilityKind, Faction, RETAIL_COMMANDERS, SquadRole, UnitVariant,
    roster_unit, variant_blueprint,
};

/// Most soldiers a modded squad may have.
pub const MAX_SQUAD_MODELS: u32 = 12;
/// Bound on every amount without a tighter one, far above any real value.
const MAX_AMOUNT: f64 = 100_000.0;
const T70_SQUAD: &str = "t-70m_mp";

/// Mod packs in play and what they added to an [`ArmyStatsDb`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ModState {
    /// Applied packs, in load order.
    pub applied: Vec<AppliedMod>,
    pub custom_factions: CustomFactionRegistry,
    /// Every squad a pack added, by id, with the retail squad it descends from. The client
    /// takes models, sounds and icons from that one.
    pub added_squads: BTreeMap<String, String>,
    /// Changed squads a base building trains, as they train. `ArmyStatsDb::roster_blueprint`
    /// would otherwise put some back to their retail price.
    pub(crate) trained: BTreeMap<String, UnitBlueprintStats>,
}

impl ModState {
    /// Hash of the load order in play, the same as the lobby's
    /// [`mod_set_hash`](poz2_vfs::mod_set_hash).
    pub fn set_hash(&self) -> String {
        mod_set_hash(&self.applied)
    }
}

/// Why a pack was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModOverrideError {
    pub mod_id: String,
    /// Override file, when the error belongs to one.
    pub file: Option<String>,
    /// Entry and field, such as `squads.riflemen.cost_mp`. May be empty.
    pub at: String,
    pub message: String,
}

impl fmt::Display for ModOverrideError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "mod '{}': ", self.mod_id)?;
        if let Some(file) = &self.file {
            write!(f, "{file}: ")?;
        }
        if !self.at.is_empty() {
            write!(f, "{}: ", self.at)?;
        }
        f.write_str(&self.message)
    }
}

impl std::error::Error for ModOverrideError {}

/// What one pack did, by resolved id.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ModApplyReport {
    pub mod_id: String,
    pub weapons_changed: Vec<String>,
    pub squads_changed: Vec<String>,
    pub squads_added: Vec<String>,
    pub abilities_changed: Vec<String>,
    pub factions_added: Vec<String>,
    /// Legal entries that do nothing, such as a percentage of zero.
    pub warnings: Vec<String>,
}

/// One changed number: `240` replaces the value, `"+10%"`, `"-25%"` and `"x1.5"` scale it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum StatChange {
    Set(f64),
    Scale(f64),
}

impl StatChange {
    fn parse(text: &str) -> Result<Self, String> {
        let bad = || {
            format!("'{text}' is not a stat change: write a number, \"+10%\", \"-25%\" or \"x1.5\"")
        };
        // `f64::from_str` also takes "inf", "nan" and a sign of its own.
        let number = |s: &str| {
            let plain = s.starts_with(|c: char| c.is_ascii_digit())
                && s.bytes().all(|b| b.is_ascii_digit() || b == b'.');
            plain
                .then(|| s.parse::<f64>().ok())
                .flatten()
                .ok_or_else(bad)
        };
        let t = text.trim();
        let scale = if let Some(factor) = t.strip_prefix('x') {
            number(factor)?
        } else {
            let percent = t.strip_suffix('%').ok_or_else(bad)?;
            // A bare "110%" could mean either times 1.1 or plus 110 percent.
            if let Some(p) = percent.strip_prefix('+') {
                (100.0 + number(p)?) / 100.0
            } else if let Some(p) = percent.strip_prefix('-') {
                (100.0 - number(p)?) / 100.0
            } else {
                return Err(bad());
            }
        };
        if scale < 0.0 {
            return Err(format!("'{text}' takes away more than there is"));
        }
        Ok(Self::Scale(scale))
    }

    fn apply(self, base: f64) -> f64 {
        match self {
            Self::Set(value) => value,
            Self::Scale(factor) => base * factor,
        }
    }
}

impl<'de> Deserialize<'de> for StatChange {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl de::Visitor<'_> for Visitor {
            type Value = StatChange;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a number, \"+10%\", \"-25%\" or \"x1.5\"")
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<StatChange, E> {
                Ok(StatChange::Set(v as f64))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<StatChange, E> {
                Ok(StatChange::Set(v as f64))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<StatChange, E> {
                Ok(StatChange::Set(v))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<StatChange, E> {
                StatChange::parse(v).map_err(E::custom)
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct OverrideFile {
    weapons: BTreeMap<String, WeaponPatch>,
    squads: BTreeMap<String, SquadPatch>,
    commander_abilities: BTreeMap<String, AbilityPatch>,
    factions: BTreeMap<String, CustomFactionSpec>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct SquadPatch {
    /// Set on a new squad: the squad it starts as a copy of.
    base: Option<String>,
    display_name: Option<String>,
    help_text: Option<String>,
    brief_text: Option<String>,
    extra_text: Option<String>,
    cost_mp: Option<StatChange>,
    cost_mun: Option<StatChange>,
    cost_fuel: Option<StatChange>,
    popcap: Option<StatChange>,
    build_time_secs: Option<StatChange>,
    reinforce_cost_mp: Option<StatChange>,
    reinforce_time_secs: Option<StatChange>,
    models: Option<StatChange>,
    hp_per_model: Option<StatChange>,
    sight: Option<StatChange>,
    speed: Option<StatChange>,
    /// Front and rear together, before `armor_front` and `armor_rear`.
    armor: Option<StatChange>,
    armor_front: Option<StatChange>,
    armor_rear: Option<StatChange>,
    target_size: Option<StatChange>,
    /// The squad's main weapon, for this squad only.
    weapon: Option<WeaponPatch>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct WeaponPatch {
    damage: Option<StatChange>,
    /// Maximum range. The bands keep their share of it, then the band fields apply.
    range: Option<StatChange>,
    range_near: Option<StatChange>,
    range_mid: Option<StatChange>,
    range_far: Option<StatChange>,
    /// All three bands, before the single ones. `penetration` works the same way.
    accuracy: Option<StatChange>,
    accuracy_near: Option<StatChange>,
    accuracy_mid: Option<StatChange>,
    accuracy_far: Option<StatChange>,
    moving_accuracy: Option<StatChange>,
    penetration: Option<StatChange>,
    penetration_near: Option<StatChange>,
    penetration_mid: Option<StatChange>,
    penetration_far: Option<StatChange>,
    cooldown_secs: Option<StatChange>,
    reload_secs: Option<StatChange>,
    mag_size: Option<StatChange>,
    suppression: Option<StatChange>,
    aoe_radius: Option<StatChange>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct AbilityPatch {
    display_name: Option<String>,
    description: Option<String>,
    cp_required: Option<StatChange>,
    cost_mp: Option<StatChange>,
    cost_mun: Option<StatChange>,
    cost_fuel: Option<StatChange>,
    recharge_secs: Option<StatChange>,
}

/// An error inside one entry: the field below the entry, and what is wrong with it.
#[derive(Debug)]
struct FieldError {
    field: String,
    message: String,
}

type FieldResult = Result<(), FieldError>;

fn field_error(field: impl Into<String>, message: impl Into<String>) -> FieldError {
    FieldError {
        field: field.into(),
        message: message.into(),
    }
}

/// Changes the numbers of one entry, within limits, and notes changes that do nothing.
struct Patcher<'a> {
    entry: &'a str,
    /// `weapon.` while a squad's weapon is patched.
    prefix: &'static str,
    warnings: &'a mut BTreeSet<String>,
}

impl Patcher<'_> {
    fn compute(
        &mut self,
        field: &str,
        base: f64,
        change: StatChange,
        limits: (f64, f64),
    ) -> Result<f64, FieldError> {
        if matches!(change, StatChange::Scale(_)) && base == 0.0 {
            self.warnings.insert(format!(
                "{}.{}{field}: the value is 0, so a percentage changes nothing; use a number",
                self.entry, self.prefix
            ));
        }
        let value = change.apply(base);
        self.check(field, value, limits)?;
        Ok(value)
    }

    fn check(&self, field: &str, value: f64, limits: (f64, f64)) -> FieldResult {
        // A NaN is in no range, so it is refused as well.
        if (limits.0..=limits.1).contains(&value) {
            return Ok(());
        }
        Err(field_error(
            format!("{}{field}", self.prefix),
            format!("{value} is out of range ({} to {})", limits.0, limits.1),
        ))
    }

    fn num(
        &mut self,
        field: &str,
        slot: &mut f32,
        change: Option<StatChange>,
        limits: (f64, f64),
    ) -> FieldResult {
        if let Some(change) = change {
            *slot = self.compute(field, f64::from(*slot), change, limits)? as f32;
        }
        Ok(())
    }

    /// A price: whole, so the HUD shows exactly what is charged.
    fn cost(&mut self, field: &str, slot: &mut f32, change: Option<StatChange>) -> FieldResult {
        self.num(field, slot, change, (0.0, MAX_AMOUNT))?;
        if change.is_some() {
            *slot = slot.round();
        }
        Ok(())
    }

    fn count(
        &mut self,
        field: &str,
        slot: &mut u32,
        change: Option<StatChange>,
        limits: (u32, u32),
    ) -> FieldResult {
        let Some(change) = change else {
            return Ok(());
        };
        if let StatChange::Set(v) = change
            && v.fract() != 0.0
        {
            return Err(field_error(
                format!("{}{field}", self.prefix),
                format!("{v} must be a whole number"),
            ));
        }
        // Round before the limits: "-10%" of one soldier is still one soldier.
        let value = self
            .compute(field, f64::from(*slot), change, (0.0, f64::MAX))?
            .round();
        self.check(field, value, (f64::from(limits.0), f64::from(limits.1)))?;
        *slot = value as u32;
        Ok(())
    }

    fn squad(&mut self, bp: &mut UnitBlueprintStats, p: &SquadPatch) -> FieldResult {
        const POSITIVE: (f64, f64) = (0.01, MAX_AMOUNT);
        const ANY: (f64, f64) = (0.0, MAX_AMOUNT);
        // A pack that rewrites the help does not mean the game's own second line under it.
        if p.help_text.is_some() {
            bp.extra_text.clear();
        }
        for (slot, text) in [
            (&mut bp.display_name, &p.display_name),
            (&mut bp.help_text, &p.help_text),
            (&mut bp.brief_text, &p.brief_text),
            (&mut bp.extra_text, &p.extra_text),
        ] {
            if let Some(text) = text {
                slot.clone_from(text);
            }
        }
        if bp.display_name.trim().is_empty() {
            return Err(field_error("display_name", "must not be empty"));
        }
        self.cost("cost_mp", &mut bp.cost_mp, p.cost_mp)?;
        self.cost("cost_mun", &mut bp.cost_mun, p.cost_mun)?;
        self.cost("cost_fuel", &mut bp.cost_fuel, p.cost_fuel)?;
        self.count("popcap", &mut bp.popcap, p.popcap, (0, 200))?;
        self.num(
            "build_time_secs",
            &mut bp.build_time_secs,
            p.build_time_secs,
            ANY,
        )?;
        self.cost(
            "reinforce_cost_mp",
            &mut bp.reinforce_cost_mp,
            p.reinforce_cost_mp,
        )?;
        self.num(
            "reinforce_time_secs",
            &mut bp.reinforce_time_per_model_secs,
            p.reinforce_time_secs,
            ANY,
        )?;
        // A vehicle is one model; the few retail counts as a crew stay as they are.
        let most = if bp.role.is_vehicle() {
            bp.models.max(1)
        } else {
            MAX_SQUAD_MODELS
        };
        self.count("models", &mut bp.models, p.models, (1, most))?;
        self.num(
            "hp_per_model",
            &mut bp.hp_per_model,
            p.hp_per_model,
            POSITIVE,
        )?;
        self.num("sight", &mut bp.vision_radius, p.sight, (0.0, 200.0))?;
        self.num("speed", &mut bp.speed, p.speed, (0.0, 50.0))?;
        self.num("armor", &mut bp.armor_front, p.armor, ANY)?;
        self.num("armor", &mut bp.armor_rear, p.armor, ANY)?;
        self.num("armor_front", &mut bp.armor_front, p.armor_front, ANY)?;
        self.num("armor_rear", &mut bp.armor_rear, p.armor_rear, ANY)?;
        self.num(
            "target_size",
            &mut bp.target_size,
            p.target_size,
            (0.01, 1000.0),
        )?;
        if let Some(weapon) = &p.weapon {
            self.prefix = "weapon.";
            let result = self.weapon(&mut bp.weapon, weapon);
            self.prefix = "";
            result?;
        }
        Ok(())
    }

    fn weapon(&mut self, w: &mut WeaponStats, p: &WeaponPatch) -> FieldResult {
        const ANY: (f64, f64) = (0.0, MAX_AMOUNT);
        const RANGE: (f64, f64) = (0.0, 1000.0);
        const ACCURACY: (f64, f64) = (0.0, 100.0);
        self.num("damage", &mut w.damage, p.damage, ANY)?;

        if p.range.is_some() {
            let old = w.range_far;
            self.num("range", &mut w.range_far, p.range, RANGE)?;
            if old > 0.0 {
                let ratio = w.range_far / old;
                for band in [&mut w.range_near, &mut w.range_mid, &mut w.range_far_band] {
                    *band = (*band * ratio).min(w.range_far);
                }
            } else {
                w.range_near = w.range_far * 0.25;
                w.range_mid = w.range_far * 0.6;
            }
        }
        self.num("range_near", &mut w.range_near, p.range_near, RANGE)?;
        self.num("range_mid", &mut w.range_mid, p.range_mid, RANGE)?;
        if p.range_far.is_some() {
            let mut band = w.far_breakpoint();
            self.num("range_far", &mut band, p.range_far, RANGE)?;
            w.range_far_band = band;
        }
        let bands_changed =
            p.range_near.is_some() || p.range_mid.is_some() || p.range_far.is_some();
        let far = if w.range_far_band > 0.0 {
            w.range_far_band
        } else {
            w.range_far
        };
        if bands_changed
            && !(w.range_near <= w.range_mid && w.range_mid <= far && far <= w.range_far)
        {
            return Err(field_error(
                format!("{}range", self.prefix),
                format!(
                    "the bands must rise: near {} <= mid {} <= far {far} <= range {}",
                    w.range_near, w.range_mid, w.range_far
                ),
            ));
        }

        for (field, slot, all, one) in [
            ("near", &mut w.acc_near, p.accuracy, p.accuracy_near),
            ("mid", &mut w.acc_mid, p.accuracy, p.accuracy_mid),
            ("far", &mut w.acc_far, p.accuracy, p.accuracy_far),
        ] {
            self.num("accuracy", slot, all, ACCURACY)?;
            self.num(&format!("accuracy_{field}"), slot, one, ACCURACY)?;
        }
        self.num(
            "moving_accuracy",
            &mut w.moving_acc_mult,
            p.moving_accuracy,
            ACCURACY,
        )?;
        for (field, slot, all, one) in [
            ("near", &mut w.pen_near, p.penetration, p.penetration_near),
            ("mid", &mut w.pen_mid, p.penetration, p.penetration_mid),
            ("far", &mut w.pen_far, p.penetration, p.penetration_far),
        ] {
            self.num("penetration", slot, all, ANY)?;
            self.num(&format!("penetration_{field}"), slot, one, ANY)?;
        }

        // Each soldier draws his time within a spread; the spread keeps its share.
        for (field, slot, spread, change) in [
            (
                "cooldown_secs",
                &mut w.cooldown_secs,
                &mut w.cooldown_spread_secs,
                p.cooldown_secs,
            ),
            (
                "reload_secs",
                &mut w.reload_secs,
                &mut w.reload_spread_secs,
                p.reload_secs,
            ),
        ] {
            let old = *slot;
            self.num(field, slot, change, (0.0, 600.0))?;
            if change.is_some() && old > 0.0 {
                *spread *= *slot / old;
            }
        }
        self.count("mag_size", &mut w.mag_size, p.mag_size, (1, 10_000))?;
        self.num(
            "suppression",
            &mut w.suppression_per_shot,
            p.suppression,
            (0.0, 100.0),
        )?;
        self.num("aoe_radius", &mut w.aoe_radius, p.aoe_radius, (0.0, 100.0))?;
        Ok(())
    }
}

impl ArmyStatsDb {
    /// Apply one native mod pack. See [`Self::apply_mod_packs`].
    pub fn apply_mod_pack(
        &mut self,
        pack: &NativeModPack,
    ) -> Result<ModApplyReport, ModOverrideError> {
        self.apply_mod_packs(std::slice::from_ref(pack))
            .map(|mut reports| reports.remove(0))
    }

    /// Apply `packs` in order, all or none, on top of what is loaded. Call it once, when the
    /// match is created: `packs` is the load order from
    /// [`poz2_vfs::ModPackDiscovery::load_order`].
    pub fn apply_mod_packs(
        &mut self,
        packs: &[NativeModPack],
    ) -> Result<Vec<ModApplyReport>, ModOverrideError> {
        if packs.is_empty() {
            return Ok(Vec::new());
        }
        let mut next = self.clone();
        // Offline the T-70 is built from the T-34 on demand; packs change a row of its own.
        if next.live_t70.is_none() {
            next.live_t70 = Some(variant_blueprint(&next, UnitVariant::T70));
        }
        let reports = packs
            .iter()
            .map(|pack| PackRun::new(&mut next, pack)?.run())
            .collect::<Result<_, _>>()?;
        *self = next;
        Ok(reports)
    }

    /// The blueprint squad `id` fields: retail or added by a mod pack, at the price its
    /// building charges when one trains it.
    pub fn squad_blueprint(&self, id: &str) -> Option<UnitBlueprintStats> {
        roster_unit(id)
            .map(|unit| self.roster_blueprint(unit))
            .or_else(|| self.retail_unit_blueprint(id).cloned())
            .or_else(|| self.live_t70.clone().filter(|_| id == T70_SQUAD))
    }

    /// The squad id an override file's name stands for: a squad blueprint stem, else one of
    /// the short names `tuning.json` takes (`riflemen`, `panzer4`).
    fn resolve_mod_squad(&mut self, name: &str) -> Option<String> {
        let id = name.trim().to_ascii_lowercase();
        if id.is_empty() {
            return None;
        }
        if roster_unit(&id).is_some() || self.blueprints_mut().iter().any(|b| b.retail_squad == id)
        {
            return Some(id);
        }
        let key = id.replace(['-', ' '], "_");
        self.unit_blueprint_by_mod_key_mut(&key)
            .map(|bp| bp.retail_squad.clone())
    }

    /// The commander ability a name stands for: archive path, file stem (`paratroopers_mp`)
    /// or [`CommanderAbilityKind`] name (`CallInParatroopers`).
    fn resolve_mod_ability(&self, name: &str) -> Result<AbilityTarget, String> {
        let name = name.trim();
        let mut paths: BTreeSet<&str> = self
            .doctrine_abilities
            .keys()
            .map(String::as_str)
            .filter(|path| *path == name || sbps_stem(path) == name)
            .collect();
        if paths.len() > 1 {
            let list: Vec<&str> = paths.into_iter().collect();
            return Err(format!(
                "'{name}' names several abilities; use one of the full paths {}",
                list.join(", ")
            ));
        }
        let slots = || RETAIL_COMMANDERS.iter().flat_map(|c| &c.abilities);
        // The doctrine row and the older ability handler hold the terms of one card twice.
        let kinds: BTreeSet<CommanderAbilityKind> = if let Some(path) = paths.first() {
            slots()
                .filter(|slot| slot.rgd_path == *path)
                .filter_map(|slot| slot.sim_kind)
                .collect()
        } else {
            let kind = self
                .commander_abilities
                .keys()
                .copied()
                .find(|kind| format!("{kind:?}") == name);
            paths = slots()
                .filter(|slot| kind.is_some() && slot.sim_kind == kind)
                .map(|slot| slot.rgd_path)
                .filter(|path| self.doctrine_abilities.contains_key(*path))
                .collect();
            kind.into_iter().collect()
        };
        if paths.is_empty() && kinds.is_empty() {
            let known = self.doctrine_abilities.keys().map(|path| sbps_stem(path));
            return Err(unknown("commander ability", name, known));
        }
        Ok(AbilityTarget {
            paths: paths.into_iter().map(str::to_string).collect(),
            kinds,
        })
    }
}

struct AbilityTarget {
    /// Keys of `ArmyStatsDb::doctrine_abilities`.
    paths: BTreeSet<String>,
    kinds: BTreeSet<CommanderAbilityKind>,
}

/// An entry with the file it came from.
struct Entry<T> {
    file: String,
    value: T,
}

type Entries<T> = BTreeMap<String, Entry<T>>;

/// One pack being applied.
struct PackRun<'a> {
    db: &'a mut ArmyStatsDb,
    pack: &'a NativeModPack,
    weapons: Entries<WeaponPatch>,
    squads: Entries<SquadPatch>,
    abilities: Entries<AbilityPatch>,
    factions: Entries<CustomFactionSpec>,
    warnings: BTreeSet<String>,
    report: ModApplyReport,
}

impl<'a> PackRun<'a> {
    fn new(db: &'a mut ArmyStatsDb, pack: &'a NativeModPack) -> Result<Self, ModOverrideError> {
        let mut run = Self {
            db,
            pack,
            weapons: BTreeMap::new(),
            squads: BTreeMap::new(),
            abilities: BTreeMap::new(),
            factions: BTreeMap::new(),
            warnings: BTreeSet::new(),
            report: ModApplyReport {
                mod_id: pack.manifest.id.clone(),
                ..Default::default()
            },
        };
        run.check_manifest()?;
        for file in &pack.files {
            let parsed: OverrideFile = file
                .parse()
                .map_err(|message| run.error(Some(&file.path), "", message))?;
            let clash = merge("weapons", &mut run.weapons, parsed.weapons, &file.path)
                .or_else(|| merge("squads", &mut run.squads, parsed.squads, &file.path))
                .or_else(|| {
                    let abilities = parsed.commander_abilities;
                    merge(
                        "commander_abilities",
                        &mut run.abilities,
                        abilities,
                        &file.path,
                    )
                })
                .or_else(|| merge("factions", &mut run.factions, parsed.factions, &file.path));
            if let Some((at, message)) = clash {
                return Err(run.error(Some(&file.path), &at, message));
            }
        }
        run.check_kind()?;
        Ok(run)
    }

    fn error(&self, file: Option<&str>, at: &str, message: impl Into<String>) -> ModOverrideError {
        ModOverrideError {
            mod_id: self.pack.manifest.id.clone(),
            file: file.map(str::to_string),
            at: at.to_string(),
            message: message.into(),
        }
    }

    fn check_manifest(&self) -> Result<(), ModOverrideError> {
        let manifest = &self.pack.manifest;
        let applied = &self.db.mods.applied;
        if applied.iter().any(|m| m.id == manifest.id) {
            return Err(self.error(None, "", "is already applied"));
        }
        for dep in &manifest.dependencies {
            if let Some(why) = dep.unmet(applied.iter().map(|m| (m.id.as_str(), m.version))) {
                return Err(self.error(None, "", why));
            }
        }
        Ok(())
    }

    fn check_kind(&self) -> Result<(), ModOverrideError> {
        let kind = self.pack.manifest.kind;
        let added = self.squads.iter().find(|(_, e)| e.value.base.is_some());
        if let Some((id, entry)) = added
            && kind == ModPackKind::Balance
        {
            return Err(self.error(
                Some(&entry.file),
                &format!("squads.{id}.base"),
                "a balance mod cannot add squads; use kind = \"tuning\" or \"faction\"",
            ));
        }
        match (self.factions.iter().next(), kind) {
            (
                Some((id, entry)),
                ModPackKind::Balance | ModPackKind::Tuning | ModPackKind::MapPack,
            ) => Err(self.error(
                Some(&entry.file),
                &format!("factions.{id}"),
                "only a mod with kind = \"faction\" can add a faction",
            )),
            (None, ModPackKind::Faction) => {
                Err(self.error(None, "", "is a faction mod but defines no [factions.<id>]"))
            }
            _ => Ok(()),
        }
    }

    fn run(mut self) -> Result<ModApplyReport, ModOverrideError> {
        self.apply_weapons()?;
        let (added, changed): (Entries<SquadPatch>, Entries<SquadPatch>) =
            std::mem::take(&mut self.squads)
                .into_iter()
                .partition(|(_, entry)| entry.value.base.is_some());
        self.change_squads(changed)?;
        self.add_squads(added)?;
        self.change_abilities()?;
        self.add_factions()?;
        self.db.mods.applied.push(self.pack.identity());
        self.report.warnings = self.warnings.into_iter().collect();
        Ok(self.report)
    }

    /// Weapon entries change every copy of the weapon: squads' main, extra and mounted
    /// weapons, and the ones upgrades and pickups hand out.
    fn apply_weapons(&mut self) -> Result<(), ModOverrideError> {
        for (name, entry) in std::mem::take(&mut self.weapons) {
            let at = format!("weapons.{name}");
            let stem = name.trim().to_ascii_lowercase();
            let mut patcher = Patcher {
                entry: &at,
                prefix: "",
                warnings: &mut self.warnings,
            };
            let mut patch = |w: &mut WeaponStats| patcher.weapon(w, &entry.value);
            let mut found = false;
            let mut result = Ok(());

            let slot = self.db.slot_weapon(&stem);
            let mut trained = std::mem::take(&mut self.db.mods.trained);
            for bp in self
                .db
                .blueprints_mut()
                .into_iter()
                .chain(trained.values_mut())
            {
                let main = (bp.weapon.weapon_stem == stem).then_some(&mut bp.weapon);
                let mounted = bp
                    .secondary_weapons
                    .iter_mut()
                    .filter(|s| s.weapon_stem == stem)
                    .map(|s| &mut s.weapon);
                let carried = bp
                    .spawn_weapons
                    .iter_mut()
                    .map(|s| &mut s.weapon)
                    .filter(|w| w.weapon_stem == stem);
                for w in main.into_iter().chain(mounted).chain(carried) {
                    found = true;
                    result = result.and_then(|()| patch(w));
                }
            }
            self.db.mods.trained = trained;
            if let Some(mut w) = slot.filter(|_| !stem.is_empty()) {
                found = true;
                result = result.and_then(|()| patch(&mut w));
                let table = self.db.live_slot_weapons.get_or_insert_default();
                Arc::make_mut(table).insert(stem.clone(), w);
            }
            if let Err(e) = result {
                return Err(self.error(Some(&entry.file), &format!("{at}.{}", e.field), e.message));
            }
            if !found || stem.is_empty() {
                let message = unknown("weapon", &name, self.weapon_stems().iter().map(|s| &**s));
                return Err(self.error(Some(&entry.file), &at, message));
            }
            self.report.weapons_changed.push(stem);
        }
        Ok(())
    }

    fn weapon_stems(&mut self) -> BTreeSet<String> {
        let mut stems: BTreeSet<String> = self
            .db
            .live_slot_weapons
            .iter()
            .flat_map(|table| table.keys().cloned())
            .chain(
                crate::stats::RETAIL_SLOT_WEAPON_STEMS
                    .iter()
                    .map(|s| s.to_string()),
            )
            .collect();
        for bp in self.db.blueprints_mut() {
            stems.insert(bp.weapon.weapon_stem.clone());
            stems.extend(bp.secondary_weapons.iter().map(|s| s.weapon_stem.clone()));
        }
        stems.remove("");
        stems
    }

    fn unknown_squad(&mut self, name: &str) -> String {
        let known: BTreeSet<String> = self
            .db
            .blueprints_mut()
            .into_iter()
            .map(|bp| bp.retail_squad.clone())
            .filter(|id| !id.is_empty())
            .collect();
        unknown("squad", name, known.iter().map(String::as_str))
    }

    fn change_squads(&mut self, changed: Entries<SquadPatch>) -> Result<(), ModOverrideError> {
        let mut done: BTreeMap<String, String> = BTreeMap::new();
        for (name, entry) in changed {
            let at = format!("squads.{name}");
            let Some(id) = self.db.resolve_mod_squad(&name) else {
                let mut message = self.unknown_squad(&name);
                message.push_str(". A new squad needs `base = \"<squad to copy>\"`");
                return Err(self.error(Some(&entry.file), &at, message));
            };
            if let Some(first) = done.insert(id.clone(), name.clone()) {
                let message =
                    format!("'{first}' and '{name}' are both squad '{id}'; keep one entry");
                return Err(self.error(Some(&entry.file), &at, message));
            }
            let mut trained = roster_unit(&id).map(|unit| self.db.roster_blueprint(unit));
            let mut patcher = Patcher {
                entry: &at,
                prefix: "",
                warnings: &mut self.warnings,
            };
            let result = self
                .db
                .blueprints_mut()
                .into_iter()
                .filter(|bp| bp.retail_squad == id)
                .chain(trained.as_mut())
                .try_for_each(|bp| patcher.squad(bp, &entry.value));
            if let Err(e) = result {
                return Err(self.error(Some(&entry.file), &format!("{at}.{}", e.field), e.message));
            }
            if let Some(bp) = trained {
                self.db.mods.trained.insert(id.clone(), bp);
            }
            self.report.squads_changed.push(id);
        }
        self.report.squads_changed.sort();
        Ok(())
    }

    /// New squads copy their base after this pack changed it. A base may itself be new, so
    /// each round adds the squads whose base is ready.
    fn add_squads(&mut self, mut waiting: Entries<SquadPatch>) -> Result<(), ModOverrideError> {
        while !waiting.is_empty() {
            let ready = waiting
                .iter()
                .find(|(_, e)| !waiting.contains_key(&base_of(&e.value)))
                .map(|(id, _)| id.clone());
            let Some(id) = ready else {
                let (id, entry) = waiting.iter().next().expect("not empty");
                let ring: Vec<&str> = waiting.keys().map(String::as_str).collect();
                return Err(self.error(
                    Some(&entry.file),
                    &format!("squads.{id}.base"),
                    format!(
                        "these squads copy each other in a ring: {}",
                        ring.join(", ")
                    ),
                ));
            };
            let entry = waiting.remove(&id).expect("just found");
            self.add_squad(&id, &entry)?;
            self.report.squads_added.push(id);
        }
        self.report.squads_added.sort();
        Ok(())
    }

    fn add_squad(&mut self, id: &str, entry: &Entry<SquadPatch>) -> Result<(), ModOverrideError> {
        let at = format!("squads.{id}");
        let file = Some(entry.file.as_str());
        check_mod_id(id).map_err(|message| self.error(file, &at, message))?;
        if self.db.resolve_mod_squad(id).is_some() {
            let message = format!("'{id}' exists already; remove `base` to change it");
            return Err(self.error(file, &format!("{at}.base"), message));
        }
        let base_name = &base_of(&entry.value);
        let base = self.db.resolve_mod_squad(base_name);
        let blueprint = base.as_deref().and_then(|b| self.db.squad_blueprint(b));
        let (Some(base), Some(mut bp)) = (base, blueprint) else {
            let message = self.unknown_squad(base_name);
            return Err(self.error(file, &format!("{at}.base"), message));
        };
        bp.retail_squad = id.to_string();
        let mut patcher = Patcher {
            entry: &at,
            prefix: "",
            warnings: &mut self.warnings,
        };
        patcher
            .squad(&mut bp, &entry.value)
            .map_err(|e| self.error(file, &format!("{at}.{}", e.field), e.message))?;

        // What the sim looks up by squad id: its command card, hull size and live data mark.
        let db = &mut *self.db;
        if let Some(mut kit) = db.squad_kits.get(&base).cloned() {
            kit.sbps = id.to_string();
            Arc::make_mut(&mut db.squad_kits).insert(id.to_string(), kit);
        }
        if let Some(hull) = db.vehicle_hulls.get(&base).copied() {
            Arc::make_mut(&mut db.vehicle_hulls).insert(id.to_string(), hull);
        }
        if db.live_squads.contains(&base) {
            db.live_squads.insert(id.to_string());
        }
        let retail = db.mods.added_squads.get(&base).cloned().unwrap_or(base);
        db.mods.added_squads.insert(id.to_string(), retail);
        db.roster_units.insert(id.to_string(), bp);
        Ok(())
    }

    fn change_abilities(&mut self) -> Result<(), ModOverrideError> {
        let mut done: BTreeMap<String, String> = BTreeMap::new();
        let mut kinds_done = BTreeSet::new();
        for (name, entry) in std::mem::take(&mut self.abilities) {
            let at = format!("commander_abilities.{name}");
            let file = Some(entry.file.as_str());
            let mut target = self
                .db
                .resolve_mod_ability(&name)
                .map_err(|message| self.error(file, &at, message))?;
            // Two cards may share one older handler: it follows the first, once.
            target.kinds.retain(|kind| kinds_done.insert(*kind));
            for path in &target.paths {
                if let Some(first) = done.insert(path.clone(), name.clone()) {
                    let message =
                        format!("'{first}' and '{name}' are both '{path}'; keep one entry");
                    return Err(self.error(file, &at, message));
                }
            }
            let mut patcher = Patcher {
                entry: &at,
                prefix: "",
                warnings: &mut self.warnings,
            };
            let result = patch_ability(self.db, &mut patcher, &target, &entry.value);
            if let Err(e) = result {
                return Err(self.error(file, &format!("{at}.{}", e.field), e.message));
            }
            self.report.abilities_changed.push(name);
        }
        Ok(())
    }

    fn add_factions(&mut self) -> Result<(), ModOverrideError> {
        for (id, entry) in std::mem::take(&mut self.factions) {
            let at = format!("factions.{id}");
            let file = Some(entry.file.as_str());
            check_mod_id(&id).map_err(|message| self.error(file, &at, message))?;
            let def = self
                .resolve_faction(&id, entry.value)
                .map_err(|e| self.error(file, &format!("{at}.{}", e.field), e.message))?;
            self.db
                .mods
                .custom_factions
                .register(def)
                .map_err(|message| self.error(file, &at, message))?;
            self.report.factions_added.push(id);
        }
        Ok(())
    }

    fn resolve_faction(
        &mut self,
        id: &str,
        spec: CustomFactionSpec,
    ) -> Result<CustomFactionDef, FieldError> {
        if spec.display_name.trim().is_empty() {
            return Err(field_error("display_name", "must not be empty"));
        }
        let base_faction = Faction::from_code(&spec.base_faction).ok_or_else(|| {
            let codes = Faction::all().map(Faction::code).join(", ");
            field_error(
                "base_faction",
                format!("'{}' is not one of {codes}", spec.base_faction),
            )
        })?;
        let starting_hq = match spec.starting_hq {
            None => hq_blueprint(base_faction).to_string(),
            Some(hq) if Faction::all().map(hq_blueprint).contains(&hq.as_str()) => hq,
            Some(hq) => {
                let known = Faction::all().map(hq_blueprint);
                return Err(field_error(
                    "starting_hq",
                    unknown("headquarters", &hq, known.into_iter()),
                ));
            }
        };
        let starting_engineer = self.faction_squad("starting_engineer", &spec.starting_engineer)?;
        let role = self
            .db
            .squad_blueprint(&starting_engineer)
            .map(|bp| bp.role);
        if role != Some(SquadRole::Pioneer) {
            return Err(field_error(
                "starting_engineer",
                format!("'{starting_engineer}' is not an engineer squad, so it cannot build"),
            ));
        }

        if spec.roster.is_empty() {
            return Err(field_error("roster", "needs at least one squad"));
        }
        let mut roster: Vec<CustomRosterEntry> = Vec::with_capacity(spec.roster.len());
        for (i, unit) in spec.roster.into_iter().enumerate() {
            let squad = self.faction_squad(&format!("roster[{i}].squad"), &unit.squad)?;
            let building = building_from_code(&unit.building).ok_or_else(|| {
                field_error(
                    format!("roster[{i}].building"),
                    format!(
                        "'{}' is not one of hq, barracks, support_depot, motor_pool, tank_depot",
                        unit.building
                    ),
                )
            })?;
            if roster.iter().any(|r| r.squad == squad) {
                return Err(field_error(
                    format!("roster[{i}].squad"),
                    format!("'{squad}' is listed twice"),
                ));
            }
            roster.push(CustomRosterEntry { squad, building });
        }

        let mut commanders = spec.commanders;
        let mut ids = BTreeSet::new();
        for (i, commander) in commanders.iter_mut().enumerate() {
            let at = |field: &str| format!("commanders[{i}].{field}");
            check_mod_id(&commander.id).map_err(|m| field_error(at("id"), m))?;
            if !ids.insert(commander.id.clone()) {
                let message = format!("'{}' is used twice", commander.id);
                return Err(field_error(at("id"), message));
            }
            if commander.display_name.trim().is_empty() {
                return Err(field_error(at("display_name"), "must not be empty"));
            }
            if !(1..=COMMANDER_SLOTS).contains(&commander.abilities.len()) {
                let message = format!("needs 1 to {COMMANDER_SLOTS} abilities");
                return Err(field_error(at("abilities"), message));
            }
            let mut paths = Vec::with_capacity(commander.abilities.len());
            for name in &commander.abilities {
                let target = self
                    .db
                    .resolve_mod_ability(name)
                    .map_err(|m| field_error(at("abilities"), m))?;
                let Some(path) = target.paths.into_iter().next() else {
                    let message = format!("'{name}' is on no commander card");
                    return Err(field_error(at("abilities"), message));
                };
                if paths.contains(&path) {
                    let message = format!("'{name}' is listed twice");
                    return Err(field_error(at("abilities"), message));
                }
                paths.push(path);
            }
            commander.abilities = paths;
        }
        Ok(CustomFactionDef {
            id: id.to_string(),
            display_name: spec.display_name,
            description: spec.description,
            side: spec.side,
            base_faction,
            starting_hq,
            starting_engineer,
            roster,
            commanders,
        })
    }

    fn faction_squad(&mut self, field: &str, name: &str) -> Result<String, FieldError> {
        match self.db.resolve_mod_squad(name) {
            Some(id) => Ok(id),
            None => Err(field_error(field, self.unknown_squad(name))),
        }
    }
}

/// The squad a new squad copies, spelt as ids are.
fn base_of(patch: &SquadPatch) -> String {
    let base = patch.base.as_deref().unwrap_or_default();
    base.trim().to_ascii_lowercase()
}

/// Add `from` to `into`. Returns where and why when an entry is there already.
fn merge<T>(
    section: &str,
    into: &mut Entries<T>,
    from: BTreeMap<String, T>,
    file: &str,
) -> Option<(String, String)> {
    for (key, value) in from {
        if let Some(first) = into.get(&key) {
            let message = format!("is also in {}; keep one entry", first.file);
            return Some((format!("{section}.{key}"), message));
        }
        let file = file.to_string();
        into.insert(key, Entry { file, value });
    }
    None
}

fn patch_ability(
    db: &mut ArmyStatsDb,
    patcher: &mut Patcher<'_>,
    target: &AbilityTarget,
    p: &AbilityPatch,
) -> FieldResult {
    const SECS: (f64, f64) = (0.0, 3600.0);
    const CP: (u32, u32) = (0, 30);
    let priced = p.cost_mp.is_some() || p.cost_mun.is_some() || p.cost_fuel.is_some();
    let passive_error = || {
        field_error(
            if priced { "cost" } else { "recharge_secs" },
            "a passive ability unlocks by itself; only cp_required and the texts can change",
        )
    };
    for path in &target.paths {
        let Some(mut spec) = db.doctrine_abilities.get(path).cloned() else {
            continue;
        };
        if spec.is_passive && (priced || p.recharge_secs.is_some()) {
            return Err(passive_error());
        }
        if priced && spec.priced_by_squads {
            // The card charged its squads' price: start from that, then it has its own.
            let effect = DoctrineAbility::by_path(path).map(DoctrineAbility::effect);
            if let Some(DoctrineEffect::CallIn { squads, .. }) = effect {
                let units = || squads.iter().filter_map(|s| db.doctrine_unit(s));
                spec.cost_mp = units().map(|bp| bp.cost_mp).sum();
                spec.cost_mun = units().map(|bp| bp.cost_mun).sum();
                spec.cost_fuel = units().map(|bp| bp.cost_fuel).sum();
            }
            spec.priced_by_squads = false;
        }
        patcher.count("cp_required", &mut spec.cp_required, p.cp_required, CP)?;
        patcher.cost("cost_mp", &mut spec.cost_mp, p.cost_mp)?;
        patcher.cost("cost_mun", &mut spec.cost_mun, p.cost_mun)?;
        patcher.cost("cost_fuel", &mut spec.cost_fuel, p.cost_fuel)?;
        patcher.num(
            "recharge_secs",
            &mut spec.recharge_secs,
            p.recharge_secs,
            SECS,
        )?;
        if let Some(text) = &p.display_name {
            spec.display_name.clone_from(text);
        }
        if let Some(text) = &p.description {
            spec.description.clone_from(text);
        }
        db.doctrine_abilities.insert(path.clone(), spec);
    }
    for kind in &target.kinds {
        let Some(spec) = db.commander_abilities.get_mut(kind) else {
            continue;
        };
        if spec.is_passive && (priced || p.recharge_secs.is_some()) {
            // The card itself was checked above.
            if target.paths.is_empty() {
                return Err(passive_error());
            }
            continue;
        }
        patcher.count("cp_required", &mut spec.cp_required, p.cp_required, CP)?;
        patcher.cost("cost_mp", &mut spec.cost_mp, p.cost_mp)?;
        patcher.cost("cost_mun", &mut spec.cost_mun, p.cost_mun)?;
        patcher.cost("cost_fuel", &mut spec.cost_fuel, p.cost_fuel)?;
        patcher.num(
            "recharge_secs",
            &mut spec.recharge_secs,
            p.recharge_secs,
            SECS,
        )?;
        if let Some(text) = &p.display_name {
            spec.display_name.clone_from(text);
        }
        if let Some(text) = &p.description {
            spec.description.clone_from(text);
        }
    }
    Ok(())
}

/// "unknown squad 'riflmen'; did you mean 'riflemen_squad_mp'?"
fn unknown<'s>(what: &str, name: &str, known: impl Iterator<Item = &'s str>) -> String {
    let typed = name.trim().to_ascii_lowercase();
    let near = known
        .map(|k| {
            let distance = if k.contains(&typed) {
                1
            } else {
                prefix_distance(&typed, k)
            };
            (distance, k.len(), k)
        })
        .min()
        .filter(|(distance, ..)| typed.len() >= 4 && *distance <= typed.len() / 4);
    match near {
        Some((.., k)) => format!("unknown {what} '{name}'; did you mean '{k}'?"),
        None => format!("unknown {what} '{name}'"),
    }
}

/// Fewest edits that turn `a` into the start of `b`: ids carry endings (`_squad_mp`) that a
/// modder may leave out.
fn prefix_distance(a: &str, b: &str) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.bytes().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.bytes().enumerate() {
            let substitute = diagonal + usize::from(ca != cb);
            diagonal = row[j + 1];
            row[j + 1] = substitute.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row.into_iter().min().unwrap_or(0)
}

#[cfg(test)]
mod tests;
