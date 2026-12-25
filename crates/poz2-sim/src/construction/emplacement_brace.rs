//! Emplacements that brace against fire.
//!
//! *  **British Brace** (`brit_emplacement_braced_mp`): `duration_time` 20 s,
//!    `recharge_time` 75 s, `health_maximum_modifier` x4 (every hit counts a quarter),
//!    `armor_modifier` +5 and `enable_weapon_modifier` -1 on every hardpoint (the emplacement
//!    holds its fire while braced). Works on the Bofors, the 17-pounder and the mortar pit.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use serde::{Deserialize, Serialize};
use crate::*;
use crate::protocol::FieldDefenseKind;

/// `brit_emplacement_braced_mp` `duration_time`.
pub const BRACE_DURATION_SECS: f32 = 20.0;
/// `brit_emplacement_braced_mp` `recharge_time`.
pub const BRACE_RECHARGE_SECS: f32 = 75.0;
/// `health_maximum_modifier` (multiplication) while braced.
pub const BRACE_HEALTH_MAX_MULT: f32 = 4.0;
/// Damage a braced emplacement takes per point dealt: four times the health, a quarter of
/// the damage.
pub const BRACE_DAMAGE_MULT: f32 = 1.0 / BRACE_HEALTH_MAX_MULT;
/// `armor_modifier` (addition) while braced.
pub const BRACE_ARMOR_ADD: f32 = 5.0;

/// A braced British emplacement.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BraceState {
    /// Seconds left braced (0: not braced).
    pub remaining_secs: f32,
    /// Seconds until Brace can be used again.
    pub cooldown_secs: f32,
}

impl SimWorld {
    // ---- 2. brace and fighting positions -----------------------------------------------

    /// Whether `kind` can brace (`brit_emplacement_braced_mp`).
    pub fn emplacement_can_brace(kind: FieldDefenseKind) -> bool {
        matches!(
            kind,
            FieldDefenseKind::Bofors
                | FieldDefenseKind::SeventeenPounder
                | FieldDefenseKind::MortarPit
        )
    }

    /// [`SimCommand::BraceEmplacement`]: a complete British emplacement braces for
    /// [`BRACE_DURATION_SECS`].
    pub fn brace_emplacement(&mut self, player_id: PlayerId, defense_id: u32) -> bool {
        let Some((x, z)) = self
            .field_defenses
            .iter()
            .find(|d| {
                d.id == defense_id
                    && d.owner == player_id
                    && !d.destroyed
                    && d.build_progress >= 0.999
                    && d.faction == Faction::British
                    && Self::emplacement_can_brace(d.kind)
            })
            .map(|d| (d.x, d.z))
        else {
            return false;
        };
        let state = self.m42.braces.entry(defense_id).or_insert(BraceState {
            remaining_secs: 0.0,
            cooldown_secs: 0.0,
        });
        if state.remaining_secs > 0.0 || state.cooldown_secs > 0.0 {
            return false;
        }
        state.remaining_secs = BRACE_DURATION_SECS;
        state.cooldown_secs = BRACE_DURATION_SECS + BRACE_RECHARGE_SECS;
        self.push_ticker(x, z, "BRACED!", TickerKind::Xp);
        true
    }

    /// Seconds field defense `id` stays braced (0 when it is not).
    pub fn brace_remaining_secs(&self, defense_id: u32) -> f32 {
        self.m42
            .braces
            .get(&defense_id)
            .map_or(0.0, |b| b.remaining_secs)
    }

    /// Seconds until field defense `id` can brace again.
    pub fn brace_cooldown_secs(&self, defense_id: u32) -> f32 {
        self.m42
            .braces
            .get(&defense_id)
            .map_or(0.0, |b| b.cooldown_secs)
    }

    /// Whether field defense `id` is braced (holds fire, takes a quarter damage).
    pub fn defense_braced(&self, defense_id: u32) -> bool {
        self.brace_remaining_secs(defense_id) > 0.0
    }

    /// Multiplier on damage dealt to field defense `id`.
    pub(crate) fn m42_defense_damage_mult(&self, defense_id: u32) -> f32 {
        if self.defense_braced(defense_id) {
            BRACE_DAMAGE_MULT
        } else {
            1.0
        }
    }

    pub(crate) fn m42_step_braces(&mut self) {
        let live: std::collections::BTreeSet<u32> = self
            .field_defenses
            .iter()
            .filter(|d| !d.destroyed)
            .map(|d| d.id)
            .collect();
        let mut ended = Vec::new();
        for (id, b) in self.m42.braces.iter_mut() {
            let was = b.remaining_secs > 0.0;
            b.remaining_secs = (b.remaining_secs - SIM_DT).max(0.0);
            b.cooldown_secs = (b.cooldown_secs - SIM_DT).max(0.0);
            if was && b.remaining_secs <= 0.0 {
                ended.push(*id);
            }
        }
        self.m42
            .braces
            .retain(|id, b| live.contains(id) && (b.remaining_secs > 0.0 || b.cooldown_secs > 0.0));
        for id in ended {
            if let Some((x, z)) = self
                .field_defenses
                .iter()
                .find(|d| d.id == id)
                .map(|d| (d.x, d.z))
            {
                self.push_ticker(x, z, "BRACE ENDED", TickerKind::Xp);
            }
        }
    }
}
