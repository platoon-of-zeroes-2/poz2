//! Squad-wide grenade assaults: every thrower's own grenade, spread and staggered.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
// ---- grenade assaults (BUG-154) ----------------------------------------------------------

/// Milestone 58 state: the grenade-assault volleys in the hand and in the air.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct M58State {
    /// Squads winding up a grenade assault, with the damage of each man's grenade.
    pub pending_volleys: std::collections::BTreeMap<crate::SquadId, f32>,
    /// Grenades in the air that burst with this damage instead of their payload's.
    pub grenade_damage: std::collections::BTreeMap<u32, f32>,
}

/// Retail abilities with `squad_caster all_entities` and a thrown anti-personnel grenade:
/// every man of the squad throws one (`assault_grenadier_squad_stielgranate_mp`,
/// `guard_troop_assault_grenade_rgd_33_sleeved_mp`, `assault_grenadier_stielgranate_mp`:
/// damage 40, radius 4). `(ability stem, damage per grenade)`.
pub const RETAIL_GRENADE_VOLLEYS: &[(&str, f32)] = &[
    ("assault_grenadier_grenade", 40.0),
    ("assault_guards_grenade_mp", 40.0),
    ("infiltration_tactics_grenade", 40.0),
];

/// The same for the anti-tank grenade: `conscript_anti_tank_grenade_assault_mp`
/// (`conscript_rpg_40_anti_tank_grenade_assault_mp`, damage 50 a grenade).
pub const RETAIL_AT_GRENADE_VOLLEYS: &[&str] = &["conscript_anti_tank_grenade_assault_mp"];

/// Metres from the aim point at which the men of a volley land their grenades.
pub const VOLLEY_SPREAD_M: f32 = 2.0;
/// Seconds between one man's grenade and the next.
pub const VOLLEY_STAGGER_SECS: f32 = 0.12;

/// Damage of each grenade when `stem` is a grenade assault, else `None`.
pub fn volley_grenade_damage(stem: &str) -> Option<f32> {
    RETAIL_GRENADE_VOLLEYS
        .iter()
        .find(|(s, _)| *s == stem)
        .map(|&(_, d)| d)
}

/// Anti-tank grenades one use of `stem` throws from a squad of `models` men.
pub fn at_grenade_throws(stem: &str, models: u32) -> u32 {
    if RETAIL_AT_GRENADE_VOLLEYS.contains(&stem) {
        models.max(1)
    } else {
        1
    }
}

impl crate::SimWorld {
    /// BUG-154: grenade `first` is the first man's of squad `squad_id`'s grenade assault.
    /// Give it the volley's damage and throw one more for every other living man, in a ring
    /// [`VOLLEY_SPREAD_M`] around the aim point, [`VOLLEY_STAGGER_SECS`] apart.
    pub(crate) fn m58_throw_volley(&mut self, squad_id: crate::SquadId, first: u32, damage: f32) {
        let Some(template) = self.grenades.iter().find(|g| g.id == first).cloned() else {
            return;
        };
        self.m58.grenade_damage.insert(first, damage);
        let men = self.squads.get(&squad_id).map_or(1, |s| s.models);
        for i in 1..men {
            let id = self.next_fx_id;
            self.next_fx_id += 1;
            let angle = std::f32::consts::TAU * (i - 1) as f32 / (men - 1).max(1) as f32;
            let delay = VOLLEY_STAGGER_SECS * i as f32;
            let mut g = template.clone();
            g.id = id;
            g.target_x = template.target_x + angle.psin() * VOLLEY_SPREAD_M;
            g.target_z = template.target_z + angle.pcos() * VOLLEY_SPREAD_M;
            g.fuse_total = template.fuse_total + delay;
            g.fuse_remaining = template.fuse_remaining + delay;
            self.grenades.push(g);
            self.m58.grenade_damage.insert(id, damage);
        }
    }
}
