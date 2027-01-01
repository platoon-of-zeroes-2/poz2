//! Issue #73: whether a squad on foot fights close up or at range, told from the weapons in its
//! soldiers' hands and what they do at either distance. No unit is named here, so a balance
//! pack's squads and weapons are classed by the same rules.
//!
//! No retail field says it: `parity_audit.py field-search` finds `squad_combat_stance_ext`
//! (an empty extension on every squad), and nothing for `weapon_class`. The numbers compared are
//! the retail weapons' own (damage, accuracy, burst, aim, cooldown and reload at each band).

use crate::combat::close_quarters::{
    close_range_standoff, CLOSE_RANGE_STANDOFF_MAX_M, CLOSE_RANGE_STANDOFF_MIN_M, CLOSE_RANGE_STANDOFF_PAD_M,
};
use crate::combat::flamethrowers::flame_closing_range;
use crate::combat::weapon_cycle::fielded_dps_on_foot;
use crate::{Squad, WeaponStats};

/// Close up (m): inside the near band of most submachine guns (8 to 10 m).
pub const PROFILE_CLOSE_M: f32 = 10.0;
/// At range (m): where line infantry trades shots, short of the 35 m all small arms reach.
pub const PROFILE_FAR_M: f32 = 30.0;
/// An automatic weapon that keeps less than this of its damage at [`PROFILE_FAR_M`] is made for
/// close quarters. In patch 4.0.24336.0 submachine guns keep 0 to 0.07 of it and the
/// Sturmpioneers' StG 44 0.11. The other assault rifles still do their work at medium range and
/// are standard infantry's: the Panzergrenadiers' StG 44 (0.27), the Obersoldaten's infrared one
/// (0.36) and the Volksgrenadiers' (0.40). Then come the Vickers K (0.48), the BAR (0.49), the
/// FG 42 (0.60) and the light machine guns (over 1). The line stands in the middle of the gap
/// between the Sturmpioneers' rifle and the Panzergrenadiers' (issue #73).
pub const CLOSE_GUN_KEEPS: f32 = 0.20;
/// A squad that owes at least this share of its damage close up to such weapons fights close up:
/// a Captain's own Thompson brings 0.41 of what his section does, and they stay riflemen.
pub const CLOSE_GUNS_SHARE: f32 = 0.45;

/// Every weapon of the squad at full strength, and how many of its soldiers carry it: the slot
/// weapons (an upgrade's, a pickup's, a flamethrower), and the squad's own in every other hand.
/// Counted at full strength, so that losses do not turn riflemen into something else.
fn guns_in_hand(sq: &Squad) -> Vec<(u32, &WeaponStats)> {
    let mut free = sq.max_models.max(sq.models);
    let mut guns = Vec::new();
    for slot in &sq.slot_weapons {
        let carriers = slot.carriers.min(free);
        free -= carriers;
        guns.push((carriers, &slot.weapon));
    }
    guns.push((free, &sq.weapon));
    guns.retain(|(n, _)| *n > 0);
    guns
}

/// What one of these guns deals a second to men in the open, `dist` m away.
fn dps(w: &WeaponStats, dist: f32) -> f32 {
    fielded_dps_on_foot(w, dist, 1.0, 1.0)
}

/// What the whole squad deals a second to men in the open, `dist` m away.
pub fn squad_dps_on_foot(sq: &Squad, dist: f32) -> f32 {
    guns_in_hand(sq).into_iter().map(|(n, w)| n as f32 * dps(w, dist)).sum()
}

/// Whether `w` is an automatic weapon made for close quarters ([`CLOSE_GUN_KEEPS`]).
fn is_close_gun(w: &WeaponStats) -> bool {
    w.rounds_per_burst > 1 && dps(w, PROFILE_FAR_M) < CLOSE_GUN_KEEPS * dps(w, PROFILE_CLOSE_M)
}

/// Whether `w` hurts men close up and does not reach those at range at all: a flamethrower.
fn falls_short(w: &WeaponStats) -> bool {
    w.range_far < PROFILE_FAR_M && dps(w, PROFILE_CLOSE_M) > 0.0
}

/// Whether the squad, as it is armed now, fights close up: submachine guns, the assault rifles
/// that fade like them, and flamethrowers. Team weapons and vehicles do not.
pub fn fights_close_up(sq: &Squad) -> bool {
    if sq.role.is_vehicle() || sq.role.is_team_weapon() {
        return false;
    }
    let guns = guns_in_hand(sq);
    if flame_closing_range(sq).is_some() || guns.iter().any(|(_, w)| falls_short(w)) {
        return true;
    }
    let close_up = |guns: &[(u32, &WeaponStats)]| -> f32 {
        guns.iter().map(|(n, w)| *n as f32 * dps(w, PROFILE_CLOSE_M)).sum()
    };
    let all = close_up(&guns);
    let close_guns: Vec<_> = guns.into_iter().filter(|(_, w)| is_close_gun(w)).collect();
    all > 0.0 && close_up(&close_guns) >= CLOSE_GUNS_SHARE * all
}

/// How near (m) a squad on Smart close-in goes to men on foot. [`close_range_standoff`] knows
/// the squads that carry short weapons in half their hands. Fewer may still do most of the work,
/// so those squads too go to just outside the near band of the guns they close in for.
pub fn smart_standoff(sq: &Squad) -> Option<f32> {
    close_range_standoff(sq).or_else(|| {
        let guns = guns_in_hand(sq).into_iter().map(|(_, w)| w).filter(|w| is_close_gun(w) || falls_short(w));
        let near = guns.map(|w| w.range_near).reduce(f32::min).filter(|_| fights_close_up(sq))?;
        Some((near + CLOSE_RANGE_STANDOFF_PAD_M).clamp(CLOSE_RANGE_STANDOFF_MIN_M, CLOSE_RANGE_STANDOFF_MAX_M))
    })
}
