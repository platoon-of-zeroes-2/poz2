//! One super-heavy vehicle per player.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::*;

/// Retail super-heavy tanks: at most one of these per player on the field (live, walking on,
/// or queued). Spec stems plus their retail `attrib/sbps` names.
pub const SUPER_HEAVY_SBPS: &[&str] = &[
    "is-2_mp",
    "isu-152_mp",
    "kv-2_mp",
    "tiger_squad_mp",
    "tiger_ace_squad_mp",
    "west_german_tiger_squad_mp",
    "elefant_tank_destroyer_squad_mp",
    "jagdtiger_squad_mp",
    "jagdtiger_td_squad_mp",
    "king_tiger_squad_mp",
    "command_king_tiger_squad_mp",
    "sturmtiger_squad_mp",
    "m26_pershing_squad_mp",
    "m26_pershing_mp",
    "churchill_crocodile_squad_mp",
    "churchill_crocodile_mp",
    "churchill_avre_squad_mp",
];

/// Stem of a squad blueprint path or stem (`attrib/sbps/.../is-2_mp.rgd` -> `is-2_mp`).
fn sbps_stem(sbps: &str) -> String {
    let s = sbps.rsplit(['/', '\\']).next().unwrap_or(sbps);
    s.trim_end_matches(".rgd").to_ascii_lowercase()
}

/// Whether `sbps` (stem or `attrib/sbps` path) is a retail super-heavy tank.
pub fn is_super_heavy_sbps(sbps: &str) -> bool {
    let stem = sbps_stem(sbps);
    SUPER_HEAVY_SBPS.contains(&stem.as_str())
}

/// Whether a live squad is a super-heavy tank (by retail stem, else by display name).
pub fn squad_is_super_heavy(sq: &Squad) -> bool {
    if !sq.role.is_vehicle() {
        return false;
    }
    if !sq.retail_squad.is_empty() {
        return is_super_heavy_sbps(&sq.retail_squad);
    }
    let n = sq.display_name.to_ascii_lowercase();
    [
        "is-2",
        "isu-152",
        "kv-2",
        "tiger",
        "elefant",
        "pershing",
        "crocodile",
        "avre",
    ]
    .iter()
    .any(|k| n.contains(k))
}

/// The legacy commander call-in that fields a super-heavy tank.
pub fn commander_ability_super_heavy(ability: CommanderAbilityKind) -> bool {
    matches!(
        ability,
        CommanderAbilityKind::CallInIs2
            | CommanderAbilityKind::CallInTiger
            | CommanderAbilityKind::CallInKingTiger
            | CommanderAbilityKind::CallInPershing
    )
}

impl SimWorld {
    pub(crate) fn retail_slot_calls_super_heavy(&self, player_id: PlayerId, slot: u8) -> bool {
        let Some(commander) = self.active_retail_commander(player_id) else {
            return false;
        };
        let doctrine = commander.doctrine();
        let Some(row) = doctrine.get(slot as usize) else {
            return false;
        };
        match row.effect() {
            DoctrineEffect::CallIn { squads, .. } => squads.iter().any(|s| is_super_heavy_sbps(s)),
            _ => false,
        }
    }

    // ---------------------------------------------------------------- 16. super-heavy cap

    /// Whether `player_id` already fields a super-heavy tank: a live one (walk-ons
    /// included) or one training in a production queue.
    pub fn player_at_super_heavy_cap(&self, player_id: PlayerId) -> bool {
        let live = self
            .squads
            .values()
            .any(|s| s.owner == player_id && s.models > 0 && squad_is_super_heavy(s));
        let queued = self.buildings.iter().any(|b| {
            b.owner == player_id
                && b.production_queue
                    .iter()
                    .any(|p| p.retail_sbps.as_deref().is_some_and(is_super_heavy_sbps))
        });
        live || queued
    }
}
