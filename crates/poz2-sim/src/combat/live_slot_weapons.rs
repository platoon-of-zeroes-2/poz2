//! Slot weapons read live from the archive.
//!
//! * slot weapons: every `attrib/slot_item/**` `slot_item_bag.weapon.weapon`.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use poz2_rgd::RgdValue;
use poz2_vfs::Vfs;
use crate::stats::{patch_weapon_from_rgd, read_rgd, RgdPathIndex, WeaponStats};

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
    // Milestone 72: guns an upgrade puts on a hardpoint directly, with no slot item; and the
    // rounds and guns abilities load, which the embedded table lists by name.
    let listed = crate::stats::RETAIL_SLOT_WEAPON_STEMS.iter().map(|s| s.to_string());
    for stem in &swapped_guns.iter().cloned().chain(listed).collect::<BTreeSet<_>>() {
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
