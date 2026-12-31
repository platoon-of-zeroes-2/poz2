//! The Infantry Section's cover rule.
//!
//! * **Sandbags (BUG-472).** A sandbag wall ordered through
//!   [`crate::SimCommand::BuildFieldDefense`] took a flat 7 s whoever built it. It now costs
//!   the builder's own retail `cost_ext/time_cost/time_seconds` (Pioneers'
//!   `german_sandbag_fence` 45, Grenadiers' 60, Sappers' and Infantry Sections' 68,
//!   Riflemen's 90, Conscripts' 108) worked per man at the retail builder rate
//!   ([`crate::construction::construction_rates::retail_builder_rate`]): four Pioneers raise it in 11.7 s, two in 22.8 s.
//! * **Infantry Sections (BUG-476).** Retail `tommy_squad_mp` (`_flame`, `_recon`,
//!   `_tank_hunter`) `squad_action_apply_ext`: out of light, heavy and garrison cover the
//!   gun on `hardpoint_01` (the rifle, and the Bren or PIAT that replaces it: their
//!   `slot_item/hardpoint` is 1 too) cools down x1.2 and reloads x1.4; in cover the soldiers take
//!   x0.938 received accuracy (`tommy_squad_mp`, `_tank_hunter`). The Assault Section
//!   upgrade drops both. Before M84 the sim applied neither.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::*;

// ---------------------------------------------------------------------------------------
// BUG-476: the Infantry Section's cover rule
// ---------------------------------------------------------------------------------------

/// `tommy_squad_mp` `squad_action_apply_ext`: `cooldown_weapon_modifier` on `hardpoint_01`
/// out of cover.
pub const SECTION_OPEN_COOLDOWN_MULT: f32 = 1.2;
/// ... and `reload_weapon_modifier`.
pub const SECTION_OPEN_RELOAD_MULT: f32 = 1.4;
/// `tommy_squad_mp` `received_accuracy_modifier` in light, heavy, garrison or trench cover.
pub const SECTION_COVER_RECEIVED_ACCURACY: f32 = 0.938;
/// The Assault Section package lifts both.
pub const SECTION_ASSAULT_PACKAGE: &str = "tommy_assault_package_upgrade_mp";

/// Retail squads with the out-of-cover fire penalty.
pub const SECTION_OPEN_PENALTY: [&str; 4] = [
    "tommy_squad_mp",
    "tommy_squad_flame_mp",
    "tommy_squad_recon_mp",
    "tommy_squad_tank_hunter_mp",
];
/// Retail squads with the in-cover received accuracy.
pub const SECTION_COVER_ARMOUR: [&str; 2] = ["tommy_squad_mp", "tommy_squad_tank_hunter_mp"];

impl SimWorld {
    fn m84_section_stem<'a>(&self, sq: &'a Squad) -> Option<&'a str> {
        if !sq.role.is_infantry() || sq.role.is_team_weapon() {
            return None;
        }
        let stem = if sq.retail_squad.is_empty() {
            let british = self
                .players
                .get(sq.owner as usize)
                .is_some_and(|p| p.faction == Faction::British);
            if british && sq.role == SquadRole::LineInfantry {
                "tommy_squad_mp"
            } else {
                return None;
            }
        } else {
            sq.retail_squad.as_str()
        };
        let assault = self
            .m23
            .squads
            .get(&sq.id)
            .is_some_and(|s| s.installed_kit_upgrades.contains(SECTION_ASSAULT_PACKAGE));
        (!assault).then_some(stem)
    }

    /// Whether `sq` counts as in cover for the Section rule: light, heavy or garrisoned.
    fn m84_in_cover(sq: &Squad) -> bool {
        sq.cover != CoverLevel::Open || sq.garrisoned_in.is_some()
    }

    /// BUG-476: `(cooldown, reload)` multipliers of the guns `sq`'s men hold from the Infantry
    /// Section's retail cover rule (1.0 for everyone else, and in cover).
    pub fn section_fire_mults(&self, sq: &Squad) -> (f32, f32) {
        match self.m84_section_stem(sq) {
            Some(stem) if SECTION_OPEN_PENALTY.contains(&stem) && !Self::m84_in_cover(sq) => {
                (SECTION_OPEN_COOLDOWN_MULT, SECTION_OPEN_RELOAD_MULT)
            }
            _ => (1.0, 1.0),
        }
    }

    /// BUG-476: received accuracy of `sq` from the Section's cover rule.
    pub fn section_received_accuracy(&self, sq: &Squad) -> f32 {
        match self.m84_section_stem(sq) {
            Some(stem) if SECTION_COVER_ARMOUR.contains(&stem) && Self::m84_in_cover(sq) => {
                SECTION_COVER_RECEIVED_ACCURACY
            }
            _ => 1.0,
        }
    }
}
