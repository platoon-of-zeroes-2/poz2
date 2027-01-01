//! Engagement distance by weapon type: close-range squads close in, rifles keep off.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{dist_sq, SimWorld};

// =======================================================================================
// BUG-170: engagement distance by weapon type
// =======================================================================================

/// A close-range squad never stands closer than this to the men it attacks (m).
pub const CLOSE_RANGE_STANDOFF_MIN_M: f32 = 6.0;
/// ... nor further than this (m).
pub const CLOSE_RANGE_STANDOFF_MAX_M: f32 = 12.0;
/// A close-range squad stops this far outside its weapon's retail `range/near` (m), so
/// the whole formation, not only its front man, shoots inside the near band.
pub const CLOSE_RANGE_STANDOFF_PAD_M: f32 = 2.0;
/// An automatic weapon whose retail `range/mid` is at most this is a close-range weapon.
/// Live `4.0.24336.0`: MP40 8/15/35, Sten 8/15/35, Commando Sten 10/19/35, Sturmpionier
/// MP44 3/15/35, Panzergrenadier MP44 5/19/35, Shock Troops PPSh 10/17/35 all burst and sit
/// at 15-19;
/// the bolt and semi-automatic rifles (Mosin, Kar98k, Lee Enfield 8.75/25/35; Garand, SVT
/// 6/16/35; carbines 4/22/35) fire single shots.
pub const CLOSE_RANGE_WEAPON_MID_M: f32 = 20.0;
/// A portable flamethrower (retail range 7/12/20) is fought from this share of its far
/// range: 12 m, its mid band.
pub const FLAME_STANDOFF_FRAC: f32 = 0.6;

/// Whether `w` is a submachine gun or an assault rifle: a burst weapon with a short mid
/// band. Its accuracy at the far band is a fraction of its near accuracy (MP40 0.463 near,
/// 0.115 far), so a squad that stops at its 35 m far range barely hits.
pub fn weapon_is_close_range(w: &crate::WeaponStats) -> bool {
    !w.is_cannon
        && !w.is_mortar
        && w.rounds_per_burst > 1
        && w.range_far > 0.0
        && w.range_mid <= CLOSE_RANGE_WEAPON_MID_M
}

/// The distance a close-range foot squad closes to before it stands and shoots: 6-12 m.
/// `None` for squads that fight at long range (rifles, light machine guns), team weapons
/// and vehicles: those keep engaging from their weapon's far band (25-35 m).
///
/// A squad is close-range when it carries a portable flamethrower, when its main weapon
/// is a submachine gun or an assault rifle ([`weapon_is_close_range`]), or when at least
/// half its men carry such a weapon in their slots (Conscripts with PPSh).
pub fn close_range_standoff(sq: &crate::Squad) -> Option<f32> {
    if sq.role.is_vehicle() || sq.role.is_team_weapon() || sq.models == 0 {
        return None;
    }
    let clamp = |d: f32| d.clamp(CLOSE_RANGE_STANDOFF_MIN_M, CLOSE_RANGE_STANDOFF_MAX_M);
    if let Some(far) = crate::combat::flamethrowers::flame_closing_range(sq) {
        return Some(clamp(far * FLAME_STANDOFF_FRAC));
    }
    if weapon_is_close_range(&sq.weapon) {
        return Some(clamp(sq.weapon.range_near + CLOSE_RANGE_STANDOFF_PAD_M));
    }
    let slots = || {
        sq.slot_weapons
            .iter()
            .filter(|s| weapon_is_close_range(&s.weapon))
    };
    let carriers: u32 = slots().map(|s| s.carriers).sum();
    if carriers > 0 && carriers * 2 >= sq.models {
        let near = slots()
            .map(|s| s.weapon.range_near)
            .fold(f32::INFINITY, f32::min);
        return Some(clamp(near + CLOSE_RANGE_STANDOFF_PAD_M));
    }
    None
}

/// What a close-range squad on an attack-move does about the enemy infantry in front of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum CloseQuarters {
    /// Enemy infantry stands inside its stand-off: stop and shoot.
    Hold,
    /// Enemy infantry is in sight but further than its stand-off: walk at it.
    Close { x: f32, z: f32 },
}

impl SimWorld {
    /// The stand-off a squad uses against `target`: its close-range distance against men
    /// on foot in the open, `None` (weapon range) against vehicles and garrisons.
    pub(crate) fn m60_standoff_against(
        &self,
        sq: &crate::Squad,
        target: &crate::Squad,
    ) -> Option<f32> {
        if target.role.is_vehicle() || target.garrisoned_in.is_some() {
            return None;
        }
        crate::combat::weapon_profile::smart_standoff(sq)
    }

    /// BUG-170: a close-range squad on an attack-move used to stop as soon as anything
    /// stood inside its weapon's 35 m far band, where a submachine gun hits one shot in
    /// nine. It now walks at the nearest enemy infantry it can see and stops inside its
    /// stand-off. `None` when no such infantry is near: the attack-move's old rule applies
    /// (vehicles, garrisons and squads beyond the far band).
    pub(crate) fn m60_close_quarters(&self, sq: &crate::Squad) -> Option<CloseQuarters> {
        if sq.hold_fire {
            return None;
        }
        let standoff = close_range_standoff(sq)?;
        let far = sq.vet_weapon_range_far().max(standoff);
        let (d2, e) = self
            .squads
            .values()
            .filter(|e| e.team != sq.team && e.models > 0 && !e.retreating)
            .filter(|e| !e.role.is_vehicle() && e.garrisoned_in.is_none())
            .map(|e| (dist_sq(sq.x, sq.z, e.x, e.z), e))
            .filter(|(d2, _)| *d2 <= far * far)
            .filter(|(_, e)| {
                self.is_squad_visible_to_team(e.id, sq.team)
                    && !self.line_blocked_by_smoke(sq.x, sq.z, e.x, e.z)
                    && !self.direct_fire_blocked_at(sq, e)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.id.cmp(&b.1.id)))?;
        Some(if d2 <= standoff * standoff {
            CloseQuarters::Hold
        } else {
            CloseQuarters::Close { x: e.x, z: e.z }
        })
    }
}
