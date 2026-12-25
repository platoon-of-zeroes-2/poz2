//! Attack stances, and when armour in reach beats the infantry an AT gun is shooting.
//!
//! * **AT guns (BUG-413).** `priority.penetration` 140 against `current_target` 8: armour
//!   in reach beats the infantry being shot.
//! * **Attack stances (BUG-414).** [`AttackStance`]: Classic (retail) holds in range.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use serde::{Deserialize, Serialize};
use crate::{SimWorld, Squad, SquadId};

/// BUG-414: how a squad given an attack order (or an attack-move target) closes on it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AttackStance {
    /// Retail: fire from where it stands when the target is in range; walk into range
    /// only when it is not, and follow a target that leaves range.
    #[default]
    Classic,
    /// Close to the weapon's best (mid) range before firing, then hold there.
    SmartCloseIn,
    /// Classic, but never follow a target into the fog of war.
    NoFowChase,
    /// Never move for an attack: fire if in range, otherwise hold.
    StandGround,
}

impl AttackStance {
    pub const ALL: [AttackStance; 4] = [
        AttackStance::Classic,
        AttackStance::SmartCloseIn,
        AttackStance::NoFowChase,
        AttackStance::StandGround,
    ];

    /// Short label for the UI.
    pub fn label(self) -> &'static str {
        match self {
            AttackStance::Classic => "Classic",
            AttackStance::SmartCloseIn => "Smart close-in",
            AttackStance::NoFowChase => "No fog chase",
            AttackStance::StandGround => "Stand ground",
        }
    }
}

/// BUG-413: whether `attacker`'s focus on a non-vehicle gives way to a vehicle in reach.
/// Only AT guns with Prioritize Vehicles on: retail AT gun weapons weight
/// `priority.penetration` 140 against `priority.current_target` 8, so armour in reach
/// beats the squad already being shot.
pub fn at_focus_yields_to_vehicles(attacker: &Squad, vehicles_only: bool) -> bool {
    vehicles_only && attacker.role == crate::SquadRole::AtGun
}

impl SimWorld {
    /// BUG-414: `squad_id`'s own attack stance (`None`: its player's).
    pub(crate) fn set_squad_attack_stance(
        &mut self,
        player_id: crate::PlayerId,
        squad_id: SquadId,
        stance: Option<AttackStance>,
    ) {
        if let Some(sq) = self
            .squads
            .get_mut(&squad_id)
            .filter(|s| s.owner == player_id)
        {
            sq.attack_stance = stance;
        }
    }

    /// BUG-414: the attack stance `squad_id` follows: its own, else its player's.
    pub fn effective_attack_stance(&self, squad_id: SquadId) -> AttackStance {
        let Some(sq) = self.squads.get(&squad_id) else {
            return AttackStance::default();
        };
        sq.attack_stance.unwrap_or_else(|| {
            self.players
                .get(sq.owner as usize)
                .map(|p| p.attack_stance)
                .unwrap_or_default()
        })
    }
}

/// BUG-414: share of its full range a Classic squad walks to when its target is out of
/// range (just inside, so the target drifting a step does not restart the walk).
pub const CLASSIC_RANGE_FRACTION: f32 = 0.97;

/// BUG-414: `(distance, engage range, target x, target z, target seen)` of an attack order
/// as `stance` plays it: `(distance, engage, x, z)`, the squad holding while
/// `distance <= engage`. Stand ground never moves; no-fog-chase holds while the target
/// is hidden.
pub fn stance_gap(stance: AttackStance, gap: (f32, f32, f32, f32, bool)) -> (f32, f32, f32, f32) {
    let (dist, engage, x, z, seen) = gap;
    let engage = match stance {
        AttackStance::StandGround => f32::INFINITY,
        AttackStance::NoFowChase if !seen => f32::INFINITY,
        _ => engage,
    };
    (dist, engage, x, z)
}
