//! #132: whether a gun's round on its way is a high-explosive shell or an armour-piercing dart.
//!
//! Every round of 105 mm and up wore the glowing tracer dart of a tank gun at its fattest, with
//! a flame wake behind it: a Brummbaer's 150 mm shell read as a finned rocket under its exhaust.
//! Retail says what each weapon fires (`weapon_bag.fx_munition_name`): one that bursts as an
//! artillery shell is drawn as that shell, a blunt body of steel with the spot of a tracer in
//! its base; everything else keeps the dart.

use std::collections::HashMap;

use bevy::prelude::*;
use poz2_rgd::{RgdFile, RgdValue};
use poz2_sim::combat::weapon_stem::WeaponStem;
use poz2_vfs::Vfs;

use crate::VfsResource;
use crate::rounds_in_flight::ShellClass;

/// The least bore (mm) of a gun that throws a heavy shell.
pub(crate) const HEAVY_BORE_MM: f32 = 100.0;

/// Which of retail's guns fire high explosive, by `attrib/weapon` stem.
#[derive(Resource, Default)]
pub(crate) struct GunShells(HashMap<String, bool>);

impl GunShells {
    /// Read from the weapons of the installed game.
    pub(crate) fn read(vfs: &Vfs) -> Self {
        let gun = |p: &str| {
            // data-driven-ok: the archive's own folders, not a weapon's name
            p.starts_with("attrib/weapon/")
                // data-driven-ok: the file type
                && p.ends_with(".rgd")
                // data-driven-ok: folders again
                && ["/ballistic_weapon/", "/heavy_artillery/", "/light_artillery/"].iter().any(|dir| p.contains(dir))
        };
        let book = vfs.iter().filter(|e| gun(&e.vfs_path)).filter_map(|e| {
            let stem = e.vfs_path.rsplit('/').next()?.strip_suffix(".rgd")?;
            let root = RgdFile::parse(&vfs.read_entry(e).ok()?).ok()?.root;
            let munition = root.get_path(&["weapon_bag", "fx_munition_name"]).and_then(RgdValue::as_str)?;
            // A shot's stem is cut short: keep it as the shot will say it.
            // data-driven-ok: a tank's rockets share the burst of a heavy shell, only the stem tells
            Some((shot_stem(stem), !stem.contains("rocket") && bursts_as_shell(munition)))
        });
        Self(book.collect())
    }

    /// How the round of `weapon`, `bore_mm` wide, is drawn on its way.
    pub(crate) fn class_of(&self, weapon: &str, bore_mm: f32) -> ShellClass {
        let class = ShellClass::of_bore(bore_mm);
        if matches!(class, ShellClass::Autocannon | ShellClass::LightGun) {
            return class;
        }
        match self.0.get(&shot_stem(weapon)) {
            Some(true) => ShellClass::Howitzer,
            Some(false) if bore_mm >= HEAVY_BORE_MM => ShellClass::HeavyShot,
            Some(false) => ShellClass::TankGun,
            None => class,
        }
    }
}

/// A weapon's stem as a shot carries it.
fn shot_stem(stem: &str) -> String {
    WeaponStem::new(&stem.to_ascii_lowercase()).as_str().to_string()
}

/// `shell_artillery`, `shell_light_artillery`, `shell_medium_he` and the like are high explosive;
/// `shell_88mm`, `shell_jagdtiger` and `shell_medium` go through armour.
fn bursts_as_shell(munition: &str) -> bool {
    let m = munition.to_ascii_lowercase();
    // data-driven-ok: this is the retail field, a family of values by its ending
    m.contains("shell") && (m.contains("artillery") || m.ends_with("_he"))
}

/// Read the guns anew whenever the archives are mounted.
pub(crate) fn read_gun_shells(vfs: Option<Res<VfsResource>>, mut book: ResMut<GunShells>) {
    if let Some(vfs) = vfs.filter(|v| v.is_changed()) {
        *book = GunShells::read(&vfs.vfs);
    }
}

/// How large a high-explosive shell of `bore_mm` is drawn; a 105 mm one is 1.
pub(crate) fn shell_scale(bore_mm: f32) -> f32 {
    (bore_mm / 105.0).clamp(0.7, 1.6)
}

#[cfg(test)]
#[path = "gun_shells_tests.rs"]
mod tests;
