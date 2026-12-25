//! Flamethrowers close to their own range and burn houses.
//!
//! The Royal Engineer flamethrower closes to its own range and fires the retail Tommy weapon.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{SimWorld, Squad, SquadId};
use crate::stats::{CoverMods, WeaponStats};

pub(crate) fn flame_named(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.contains("flame") || n.contains("flammen") || n.contains("roks") || n.contains("ronson")
}

fn flame_weapon_range(w: &WeaponStats) -> Option<f32> {
    if flame_named(&w.name) || flame_named(&w.weapon_stem) {
        Some(w.range_far)
    } else {
        None
    }
}

/// Range a squad should close to before it holds, when it carries a flamethrower that is
/// shorter than its rifle or Bren. A cannon tank with a flame secondary (Churchill
/// Crocodile) keeps its gun range; the flame still fires once the target is inside it.
pub fn flame_closing_range(sq: &Squad) -> Option<f32> {
    if sq.role.is_vehicle() {
        return flame_weapon_range(&sq.weapon);
    }
    let mut best: Option<f32> = None;
    for slot in &sq.slot_weapons {
        if let Some(r) = flame_weapon_range(&slot.weapon) {
            best = Some(best.map_or(r, |b: f32| b.min(r)));
        }
    }
    if sq.has_flamethrower && best.is_none() {
        best = Some(15.0);
    }
    best
}

/// Tommy flamethrower (`attrib/weapon/british/flame_throwers/tommy_flamethrower.rgd`):
/// 16 damage, range 20, heavy cover damage ×2.0, light ×1.25. The commander flame sections
/// carry it; Royal Engineers fire [`sapper_flamethrower`].
pub fn tommy_flamethrower(base: &WeaponStats) -> WeaponStats {
    let mut w = base.clone();
    w.name = "Tommy Flamethrower".to_string();
    w.weapon_stem = "tommy_flamethrower".to_string();
    w.projectile_stem = "portable_flamethrowers_mp".to_string();
    w.damage = 16.0;
    w.range_near = 7.0;
    w.range_mid = 12.0;
    w.range_far = 20.0;
    w.acc_near = 1.0;
    w.acc_mid = 1.0;
    w.acc_far = 1.0;
    w.pen_near = 2.5;
    w.pen_mid = 2.5;
    w.pen_far = 2.5;
    w.cooldown_secs = 1.5;
    w.reload_secs = 2.5;
    w.mag_size = 7;
    w.rounds_per_burst = 1;
    w.burst_duration_secs = 1.0;
    w.burst_rate_of_fire = 1.0;
    w.aim_time_secs = 0.125;
    w.moving_acc_mult = 0.5;
    w.moving_cooldown_mult = 1.0;
    w.disable_moving_firing = true;
    w.aoe_radius = 2.0;
    w.is_cannon = false;
    w.is_mortar = false;
    w.suppression_per_shot = 0.02;
    w.cover_table.heavy = CoverMods::new(1.0, 2.0, 0.1);
    w.cover_table.light = CoverMods::new(1.0, 1.25, 0.5);
    w.cover_table.garrison = CoverMods::new(1.0, 1.25, 0.0);
    w.cover_table.negative = CoverMods::new(1.0, 1.0, 1.0);
    w
}

/// Stem of the weapon British sappers fire once `sapper_flamethrower` is fitted. The
/// upgrade adds slot item `assault_engineer_flamethrower`
/// (`attrib/slot_item/aef/flame_weapon/assault_engineer_flamethrower.rgd`), whose weapon is
/// `attrib/weapon/aef/flame_throwers/assault_engineer_flamethrower.rgd`. It is not the
/// Tommy flamethrower (heavy cover ×2.0), which only the commander flame sections carry.
pub const SAPPER_FLAMETHROWER_WEAPON: &str = "assault_engineer_flamethrower";

/// The Royal Engineer flamethrower: the live `assault_engineer_flamethrower` slot weapon
/// when the archive was read (`live`), else its retail numbers (16 damage, range 20,
/// cooldown 1.25-1.75, reload 2-3 every 5-6 bursts, heavy cover damage ×1.25, garrison
/// ×1.25, light ×1.0, no firing on the move).
pub fn sapper_flamethrower(base: &WeaponStats, live: Option<WeaponStats>) -> WeaponStats {
    if let Some(mut w) = live.filter(|w| w.range_far > 1.0 && w.damage > 0.0) {
        w.name = "Flamethrower".to_string();
        w.weapon_stem = SAPPER_FLAMETHROWER_WEAPON.to_string();
        return w;
    }
    let mut w = tommy_flamethrower(base);
    w.name = "Flamethrower".to_string();
    w.weapon_stem = SAPPER_FLAMETHROWER_WEAPON.to_string();
    w.cover_table.heavy = CoverMods::new(1.0, 1.25, 0.1);
    w.cover_table.light = CoverMods::new(1.0, 1.0, 0.5);
    w.cover_table.garrison = CoverMods::new(1.0, 1.25, 0.0);
    w.cover_table.negative = CoverMods::new(1.0, 1.0, 1.5);
    w
}

impl SimWorld {
    /// BUG-168. Flame squad `attacker_id` just fired at the garrison of house `building_id`:
    /// the retail flame damage that lands on the house. The sim's flamethrowers fire far
    /// more often than the retail weapon (and a whole squad fires them), so the house is
    /// burned at the retail rate ([`crate::FLAME_HOUSE_DPS`]) for the time since this
    /// squad's last volley at it, one retail burst cycle at most.
    pub(crate) fn m60_flame_volley_on_house(
        &mut self,
        attacker_id: SquadId,
        building_id: u32,
    ) -> f32 {
        let tick = self.tick;
        let cycle = crate::building_fire::flame_cycle_ticks();
        let elapsed = match self.m60.flame_on_house.get(&attacker_id) {
            Some(&(bid, last)) if bid == building_id => tick.saturating_sub(last).min(cycle),
            _ => cycle,
        };
        self.m60
            .flame_on_house
            .insert(attacker_id, (building_id, tick));
        crate::FLAME_HOUSE_DPS * elapsed as f32 * crate::SIM_DT
    }
}
