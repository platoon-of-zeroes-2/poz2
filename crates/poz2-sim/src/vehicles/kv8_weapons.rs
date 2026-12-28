//! The KV-8's flamethrower and 45 mm gun toggle.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::*;

/// Retail KV-8 weapon toggle (`kv-8_flame_45mm_toggle_mp`, recharge 10 s).
pub const KV8_TOGGLE_STEM: &str = "kv-8_flame_45mm_toggle_mp";

// ------------------------------------------------------------------ KV-8

/// Display name of the KV-8's flamethrower ([`kv8_flamethrower_weapon`]).
pub const KV8_FLAME_WEAPON_NAME: &str = "ATO-41 Flamethrower";
/// Display name of the KV-8's 45 mm gun ([`kv8_45mm_weapon`]).
pub const KV8_GUN_WEAPON_NAME: &str = "45 mm Main Gun";

/// Whether `sq` is a KV-8.
pub fn is_kv8(sq: &Squad) -> bool {
    let key = format!("{} {}", sq.retail_squad, sq.display_name).to_ascii_lowercase();
    sq.role.is_vehicle() && (key.contains("kv-8") || key.contains("kv_8") || key.contains("kv8"))
}

/// Retail weapon file of the KV-8's flamethrower.
const KV8_FLAME_STEM: &str = "kv8_ato-41_flamethrower_mp";
/// Retail weapon file of the KV-8's 45 mm gun.
const KV8_GUN_STEM: &str = "kv-8_45mm_mp";

/// A KV-8 gun exactly as its retail file says (the embedded slot weapon table, checked
/// against the installed game), under the name the toggle goes by. Until Milestone 72
/// (BUG-348) both guns were typed in by hand: no weapon stem (no retail sound, structure or
/// cover rows) and a flame that penetrated 1 where retail has 2.5.
fn kv8_gun(stem: &str, name: &str) -> WeaponStats {
    let mut w = crate::stats::retail_slot_weapon(stem).unwrap_or_default();
    w.name = name.into();
    // The table decodes by file; whether a gun fires shells is the mount's to say.
    w.is_cannon = stem == KV8_GUN_STEM;
    w
}

/// Retail `kv8_ato-41_flamethrower_mp`: range 30, damage 10, accuracy 1, `area_effect` 3 m.
pub fn kv8_flamethrower_weapon() -> WeaponStats {
    kv8_gun(KV8_FLAME_STEM, KV8_FLAME_WEAPON_NAME)
}

/// Retail `kv-8_45mm_mp`: range 40, damage 80, penetration 140 / 80 / 60, turret 48°/s.
pub fn kv8_45mm_weapon() -> WeaponStats {
    kv8_gun(KV8_GUN_STEM, KV8_GUN_WEAPON_NAME)
}

impl SimWorld {
    /// KV-8s enter the field with the ATO-41 flamethrower up (retail hardpoint order).
    pub(crate) fn arm_new_kv8s(&mut self) {
        let gun_up = &self.m26.kv8_gun_up;
        for sq in self.squads.values_mut() {
            if is_kv8(sq) && !gun_up.contains(&sq.id) && sq.weapon.name != KV8_FLAME_WEAPON_NAME {
                sq.weapon = kv8_flamethrower_weapon();
                sq.mag_remaining = sq.weapon.mag_size;
            }
        }
    }

    /// Whether KV-8 `squad_id` has its 45 mm gun up (else the flamethrower).
    pub fn kv8_gun_active(&self, squad_id: SquadId) -> bool {
        self.m26.kv8_gun_up.contains(&squad_id)
    }

    /// `kv-8_flame_45mm_toggle_mp`: swap the KV-8 between flamethrower and 45 mm gun.
    pub(crate) fn toggle_kv8_weapon(&mut self, squad_id: SquadId) {
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return;
        };
        if !is_kv8(sq) {
            return;
        }
        let gun_up = self.m26.kv8_gun_up.contains(&squad_id);
        let next = if gun_up {
            self.m26
                .kv8_stash
                .remove(&squad_id)
                .unwrap_or_else(kv8_flamethrower_weapon)
        } else {
            self.m26
                .kv8_stash
                .remove(&squad_id)
                .unwrap_or_else(kv8_45mm_weapon)
        };
        let prev = std::mem::replace(&mut sq.weapon, next);
        sq.mag_remaining = sq.weapon.mag_size;
        sq.shot_cooldown = sq.shot_cooldown.max(1.0);
        self.m26.kv8_stash.insert(squad_id, prev);
        // The jet of a burst still playing goes out with the switch.
        self.m53.bursts.retain(|b| b.squad_id != squad_id);
        if gun_up {
            self.m26.kv8_gun_up.remove(&squad_id);
        } else {
            self.m26.kv8_gun_up.insert(squad_id);
        }
    }
}
