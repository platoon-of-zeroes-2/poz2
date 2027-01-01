//! Which model the game's own files give a structure and a weapon in a soldier's hands (#176).
//!
//! A blueprint names its model outright (`entity_blueprint_ext/animator`). A weapon does not: it
//! names a state of the soldier's animator (`weapon_bag/anim_table/visibility_name`), the
//! soldier's `.abp` lists the weapon models he may show, and the `.rgo` beside each of those says
//! which state shows it. [`ArtTable::read`] follows both ways through the mounted archives, so a
//! mod that gives a mine or a rifle another of the game's models is drawn with it.
//! [`ArtTable::offline`] is the same table written out by the same reader
//! (`retail_art_paths.rs`): it serves without an installed game, and row by row for a blueprint
//! the archives do not have.
//!
//! Only the renderer reads it. It is not part of the match's stats, so it never enters their hash.

use crate::gui::card_table::{Files, stem, text};
use crate::gui::squad_asset_audit::RETAIL_SQUAD_ASSETS;
use crate::retail_art_paths as offline;
use crate::units::{UnitArtKind, retail_kind_for_rgm, retail_rgm_of};
use poz2_rgd::{RgdTable, RgdValue};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, LazyLock, RwLock};

/// Structures the client draws besides those the sim builds.
const MORE_STRUCTURES: [&str; 1] = ["flak_emplacement_base"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ArtTable {
    /// Blueprint of a structure, emplacement, mine or wall -> its `.rgm`.
    pub structures: BTreeMap<String, String>,
    /// Weapon a slot item puts into a soldier's hands -> its `.rgm`, where the client loads it
    /// as a weapon (a grenade is drawn as it flies, not here).
    pub held: BTreeMap<String, String>,
}

static ACTIVE: LazyLock<RwLock<Arc<ArtTable>>> = LazyLock::new(|| RwLock::new(Arc::new(ArtTable::offline())));

/// The table of the mounted archives, or the offline one before any was read.
pub(crate) fn active() -> Arc<ArtTable> {
    ACTIVE.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Go by `table` from now on.
pub(crate) fn set_active(table: ArtTable) {
    *ACTIVE.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(table);
}

/// Every structure blueprint whose model the table holds.
pub(crate) fn structure_stems() -> BTreeSet<String> {
    let rows = poz2_sim::construction::retail_constructions::offline_retail_constructions();
    let mut stems: BTreeSet<String> =
        poz2_sim::construction::construction_markers::buildable_ebps(&rows).into_iter().collect();
    stems.extend(MORE_STRUCTURES.map(String::from));
    stems
}

impl ArtTable {
    pub fn offline() -> Self {
        let rows = |table: &[(&str, &str)]| table.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        Self { structures: rows(offline::STRUCTURE_MODELS), held: rows(offline::HELD_WEAPON_MODELS) }
    }

    /// What the archives mounted in `vfs` say, mods included.
    pub fn read(vfs: &poz2_vfs::Vfs) -> Self {
        let mut table = Self::offline();
        let animators = Animators::of(vfs);
        for ebp in structure_stems() {
            if let Some(rgm) = animators.structure(&ebp) {
                table.structures.insert(ebp, rgm);
            }
        }
        table.held.extend(animators.held_weapons());
        table
    }

    /// What a structure built from blueprint `ebp` is drawn as, where the client loads its model.
    pub fn structure(&self, ebp: &str) -> Option<UnitArtKind> {
        retail_kind_for_rgm(self.structures.get(&ebp.to_ascii_lowercase())?)
    }

    /// What weapon `weapon` looks like in a soldier's hands. `usual` is the look its name
    /// suggests, kept where it is the same model.
    pub fn held(&self, weapon: &str, usual: Option<UnitArtKind>) -> Option<UnitArtKind> {
        let Some(rgm) = self.held.get(&weapon.to_ascii_lowercase()) else { return usual };
        let same = usual.filter(|kind| retail_rgm_of(*kind) == Some(rgm.as_str()));
        same.or_else(|| retail_kind_for_rgm(rgm).filter(|kind| kind.is_rifle())).or(usual)
    }
}

/// `data/art/<animator>` without an ending: lower case, forward slashes, `..` resolved.
fn art_path(folder: &str, name: &str) -> String {
    let mut parts: Vec<String> = folder.split('/').filter(|p| !p.is_empty()).map(str::to_string).collect();
    for part in name.to_ascii_lowercase().split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part.to_string()),
        }
    }
    parts.join("/")
}

/// The models an `.abp` lists, in its order, with those of the `.abp` it includes.
fn listed_models(vfs: &poz2_vfs::Vfs, abp: &str, depth: u8, out: &mut Vec<String>) {
    let Ok(bytes) = vfs.read(&format!("{abp}.abp")) else { return };
    let folder = abp.rsplit_once('/').map_or("", |(folder, _)| folder);
    for line in String::from_utf8_lossy(&bytes).lines().map(str::trim).filter(|l| !l.starts_with("--")) {
        for name in line.split('"').skip(1).step_by(2).filter(|name| !name.is_empty()) {
            let path = art_path(folder, name);
            match path.strip_suffix(".abp") {
                Some(more) if depth > 0 => listed_models(vfs, more, depth - 1, out),
                Some(_) => {}
                None if out.contains(&path) => {}
                None => out.push(path),
            }
        }
    }
}

/// The states the `.rgo` beside model `path` names that show something.
fn shown_states(vfs: &poz2_vfs::Vfs, path: &str) -> BTreeSet<String> {
    let bytes = vfs.read(&format!("{path}.rgo")).unwrap_or_default();
    bytes
        .split(|b| !(b.is_ascii_alphanumeric() || *b == b'_'))
        .map(|word| String::from_utf8_lossy(word).to_ascii_lowercase())
        // data-driven-ok: how the animators end the names of the states that show something
        .filter(|word| word.ends_with("_visible") && !matches!(word.as_str(), "always_visible" | "nis_visible"))
        .collect()
}

fn find_text<'a>(table: &'a RgdTable, key: &str, out: &mut Vec<&'a str>) {
    out.extend(text(table, key));
    for entry in &table.entries {
        if let RgdValue::Table(inner) | RgdValue::List(inner) = &entry.value {
            find_text(inner, key, out);
        }
    }
}

/// Follows blueprints to the models they show.
pub(crate) struct Animators<'a> {
    pub files: Files<'a>,
    /// [`shown_states`] of the models asked for, for many soldiers carry the same weapons.
    states: RefCell<HashMap<String, BTreeSet<String>>>,
}

impl<'a> Animators<'a> {
    pub fn of(vfs: &'a poz2_vfs::Vfs) -> Self {
        Self { files: Files::with_pm(vfs), states: RefCell::default() }
    }

    /// `data/art/<animator>` of the entity `ebp`.
    pub fn animator(&self, ebp: &str) -> Option<String> {
        let root = self.files.blueprint("ebps", ebp)?;
        let name = root.get_path(&["entity_blueprint_ext", "animator"])?.as_str().filter(|a| !a.is_empty())?;
        Some(art_path("data/art", name))
    }

    /// The `.rgm` the entity `ebp` is.
    pub fn structure(&self, ebp: &str) -> Option<String> {
        let rgm = format!("{}.rgm", self.animator(ebp)?);
        self.files.vfs.get(&rgm).is_some().then_some(rgm)
    }

    /// The models soldier `ebp` may show, his weapons among them.
    pub fn soldier(&self, ebp: &str) -> Vec<String> {
        let mut models = Vec::new();
        if let Some(path) = self.animator(ebp).filter(|path| path.contains("/soldiers/")) {
            listed_models(self.files.vfs, &path, 4, &mut models);
        }
        models
    }

    /// The state of the animator that shows `weapon`.
    pub fn state_of(&self, weapon: &str) -> Option<String> {
        let root = self.files.blueprint("weapon", weapon)?;
        let state = root.get_path(&["weapon_bag", "anim_table", "visibility_name"])?.as_str()?;
        (!state.is_empty()).then(|| state.to_ascii_lowercase())
    }

    /// The one of `models` that `state` shows. The rigs shared by every rifle, launcher and
    /// pistol (`common/weapons`) know the state too and show nothing, and the cut scenes'
    /// close-ups are only for them. Of two that know it, it is the one that knows fewer others
    /// (the light MG 42 answers to every light machine gun).
    pub fn shown(&self, models: &[String], state: &str) -> Option<String> {
        let mut best: Option<(usize, &String)> = None;
        // data-driven-ok: folders of the archive, not blueprints
        for model in models.iter().filter(|m| !m.contains("/common/weapons/") && !m.ends_with("_nis")) {
            let mut known = self.states.borrow_mut();
            let states = known.entry(model.clone()).or_insert_with(|| shown_states(self.files.vfs, model));
            if states.contains(state) && best.is_none_or(|(fewest, _)| states.len() < fewest) {
                best = Some((states.len(), model));
            }
        }
        best.map(|(_, model)| format!("{model}.rgm"))
    }

    /// The entities squad `sbps` starts with or is given.
    pub fn entities(&self, sbps: &str) -> BTreeSet<String> {
        let Some(root) = self.files.blueprint("sbps", sbps) else { return BTreeSet::new() };
        let mut found = Vec::new();
        if let Some(list) = root.get_path(&["squad_loadout_ext", "unit_list"]).and_then(RgdValue::as_table) {
            find_text(list, "type", &mut found);
        }
        find_text(&root, "unit_type", &mut found);
        found.into_iter().map(str::to_string).collect()
    }

    /// The weapons the hardpoints of soldier `ebp` hold.
    #[cfg(test)]
    pub fn hardpoints(&self, ebp: &str) -> Vec<String> {
        let Some(root) = self.files.blueprint("ebps", ebp) else { return Vec::new() };
        let mut found = Vec::new();
        if let Some(combat) = root.get("combat_ext").and_then(RgdValue::as_table) {
            find_text(combat, "weapon", &mut found);
        }
        found.into_iter().map(str::to_string).collect()
    }

    /// The weapons that squad `sbps` and its upgrades put into its soldiers' hands.
    pub fn slot_weapons(&self, sbps: &str) -> BTreeSet<String> {
        let mut weapons = BTreeSet::new();
        let Some(squad) = self.files.blueprint("sbps", sbps) else { return weapons };
        let mut own = Vec::new();
        find_text(&squad, "slot_item", &mut own);
        weapons.extend(own.into_iter().filter_map(|item| self.weapon_of(item)));
        let mut upgrades = Vec::new();
        if let Some(own) = squad.get("squad_upgrade_ext").and_then(RgdValue::as_table) {
            find_text(own, "upgrade", &mut upgrades);
        }
        if let Some(own) = squad.get("squad_upgrade_apply_ext").and_then(RgdValue::as_table) {
            find_text(own, "upgrade", &mut upgrades);
        }
        for upgrade in upgrades {
            let Some(root) = self.files.blueprint("upgrade", upgrade) else { continue };
            let mut items = Vec::new();
            added_items(&root, &mut items);
            weapons.extend(items.into_iter().filter_map(|item| self.weapon_of(item)));
        }
        weapons
    }

    /// The weapon of slot item `item`.
    fn weapon_of(&self, item: &str) -> Option<String> {
        let root = self.files.blueprint("slot_item", item)?;
        let weapon = root.get_path(&["slot_item_bag", "weapon", "weapon"])?.as_str().map(stem)?;
        (!weapon.is_empty()).then(|| weapon.to_string())
    }

    /// Every weapon a slot item hands out, with its model: as the soldiers of a squad that can
    /// buy it show it, or else as most soldiers do who have such a model.
    fn held_weapons(&self) -> BTreeMap<String, String> {
        let mut votes: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
        let mut everyone: Vec<Vec<String>> = Vec::new();
        for row in RETAIL_SQUAD_ASSETS {
            let men: Vec<_> = self.entities(row.sbps).iter().map(|e| self.soldier(e)).filter(|m| !m.is_empty()).collect();
            for weapon in self.slot_weapons(row.sbps) {
                let Some(state) = self.state_of(&weapon) else { continue };
                for rgm in men.iter().filter_map(|models| self.shown(models, &state)) {
                    *votes.entry(weapon.clone()).or_default().entry(rgm).or_default() += 1;
                }
            }
            everyone.extend(men);
        }
        everyone.sort();
        everyone.dedup();
        for weapon in self.files.stems("slot_item").into_iter().filter_map(|item| self.weapon_of(item)) {
            if votes.contains_key(&weapon) {
                continue;
            }
            let Some(state) = self.state_of(&weapon) else { continue };
            for rgm in everyone.iter().filter_map(|models| self.shown(models, &state)) {
                *votes.entry(weapon.clone()).or_default().entry(rgm).or_default() += 1;
            }
        }
        let most = |votes: BTreeMap<String, usize>| votes.into_iter().rev().max_by_key(|(_, n)| *n).map(|(rgm, _)| rgm);
        let held = |rgm: &String| retail_kind_for_rgm(rgm).is_some_and(UnitArtKind::is_rifle);
        votes.into_iter().filter_map(|(weapon, votes)| Some((weapon, most(votes).filter(held)?))).collect()
    }
}

/// The slot items the actions of an upgrade add.
fn added_items<'a>(table: &'a RgdTable, out: &mut Vec<&'a str>) {
    for entry in &table.entries {
        let (RgdValue::Table(inner) | RgdValue::List(inner)) = &entry.value else { continue };
        if entry.key_hash == poz2_rgd::rgd_key_hash("slot_item_add") {
            out.extend(text(inner, "slot_item"));
        }
        added_items(inner, out);
    }
}
