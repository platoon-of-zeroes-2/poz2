//! Minimum ranges of barrages and rifle grenades, and refusing orders inside them.
//!
//! * **BUG-108** minimum range: [`SimWorld::unit_barrage_range_bounds`] and order refusal.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{dist_sq, GrenadePayload, SimWorld, Squad, SquadId, SquadRole, TickerKind};
use crate::squad_kits::{AbilityArchetype, AbilityTargetMode, RetailAbilitySpec};

impl SimWorld {
    // -----------------------------------------------------------------------------------
    // BUG-108
    // -----------------------------------------------------------------------------------

    /// `(min_range, max_range)` of `squad_id`'s barrage `ability_stem` (its main barrage
    /// when `None`): the retail barrage weapon's `range.min` and the ability's reach, for the
    /// client's inner and outer rings. `None` when the squad has no such barrage. Off-map
    /// kit calls (fired from beyond the map) have no minimum.
    pub fn unit_barrage_range_bounds(
        &self,
        squad_id: SquadId,
        ability_stem: Option<&str>,
    ) -> Option<(f32, f32)> {
        let sq = self.squads.get(&squad_id)?;
        if let Some(stem) = ability_stem
            && let Some(min) = rifle_grenade_min_range(stem)
        {
            let max = self
                .squad_kit(sq)
                .and_then(|k| k.ability(stem))
                .map_or(crate::RIFLE_GRENADE_RANGE, |a| {
                    self.effective_ability(sq, a).range_max
                });
            return Some((min, max));
        }
        if let Some(kit) = self.squad_kit(sq) {
            let a = match ability_stem {
                Some(stem) => kit.ability(stem),
                None => kit.abilities.iter().find(|a| is_main_barrage(a)),
            };
            if let Some(a) = a.map(|a| self.effective_ability(sq, a)) {
                let max = if a.range_max > 0.0 {
                    a.range_max
                } else {
                    crate::barrage_spec(sq.origin_faction, sq).map_or(0.0, |s| s.range)
                };
                let min = if self.kit_ability_is_offmap(&a.stem) {
                    0.0
                } else {
                    a.range_min
                };
                return (max > 0.0 || min > 0.0).then_some((min, max));
            }
            if ability_stem.is_some() {
                return None;
            }
        }
        if ability_stem.is_some_and(|s| s.contains("rifle_grenade"))
            || (ability_stem.is_none() && legacy_rifle_grenadier(sq))
                && crate::barrage_spec(sq.origin_faction, sq).is_none()
        {
            return Some((crate::RIFLE_GRENADE_MIN_RANGE, crate::RIFLE_GRENADE_RANGE));
        }
        let spec = crate::barrage_spec(sq.origin_faction, sq)?;
        Some((legacy_barrage_min_range(sq.role), spec.range))
    }

    fn kit_ability_is_offmap(&self, stem: &str) -> bool {
        self.stats
            .retail_kit_barrages
            .get(stem)
            .is_some_and(crate::indirect::retail_barrages::is_offmap_kit_barrage)
    }

    /// Refuse a barrage at `(x, z)` inside `squad_id`'s minimum range (ticker "TOO CLOSE").
    /// Returns whether it was refused.
    pub(crate) fn m55_refuse_inside_min_range(
        &mut self,
        squad_id: SquadId,
        ability_stem: Option<&str>,
        x: f32,
        z: f32,
    ) -> bool {
        let Some((min, _)) = self.unit_barrage_range_bounds(squad_id, ability_stem) else {
            return false;
        };
        let Some((sx, sz)) = self.squads.get(&squad_id).map(|s| (s.x, s.z)) else {
            return false;
        };
        if min <= 0.0 || dist_sq(sx, sz, x, z) >= min * min {
            return false;
        }
        self.push_ticker(x, z, "TOO CLOSE: MINIMUM RANGE", TickerKind::Bounce);
        true
    }

    /// A kit ability aimed inside its retail minimum range is refused (barrages, rifle
    /// grenades). Unit-aimed and instant abilities and off-map calls are never refused.
    pub(crate) fn m55_refuse_kit_ability(
        &mut self,
        squad_id: SquadId,
        spec: &RetailAbilitySpec,
        aim: (f32, f32),
    ) -> bool {
        let ground = matches!(
            spec.target_mode,
            AbilityTargetMode::GroundPoint
                | AbilityTargetMode::DirectionalLine
                | AbilityTargetMode::BuildingOrGround
        );
        let barrage = spec.archetype.is_barrage() || spec.archetype == AbilityArchetype::Airburst;
        let rifle = rifle_grenade_min_range(&spec.stem).is_some();
        if !ground || !(barrage || rifle) {
            return false;
        }
        self.m55_refuse_inside_min_range(squad_id, Some(&spec.stem), aim.0, aim.1)
    }

    /// A rifle-grenade throw ([`crate::SimCommand::ThrowGrenade`]) refuses targets inside
    /// its retail `range/min` ([`legacy_rifle_grenade_min_range`]).
    pub(crate) fn m55_refuse_rifle_grenade_throw(
        &mut self,
        squad_id: SquadId,
        grenade_name: &str,
        x: f32,
        z: f32,
    ) -> bool {
        let Some(sq) = self.squads.get(&squad_id) else {
            return false;
        };
        let (sx, sz) = (sq.x, sq.z);
        let min = legacy_rifle_grenade_min_range(grenade_name);
        if dist_sq(sx, sz, x, z) >= min * min {
            return false;
        }
        self.push_ticker(x, z, "TOO CLOSE: MINIMUM RANGE", TickerKind::Bounce);
        true
    }
}

/// Retail rifle-grenade `weapon_bag/range/min` by kit ability stem (m): the Grenadiers'
/// `grenadier_kar_98k_rifle_grenade_mp` 15-30. (The AT rifle grenades of Riflemen and
/// Panzerfusiliers author `min` 0.)
pub fn rifle_grenade_min_range(stem: &str) -> Option<f32> {
    match stem {
        "grenadier_rifle_grenade_ability_mp" => Some(crate::RIFLE_GRENADE_MIN_RANGE),
        _ => None,
    }
}

/// Retail `range/min` of a legacy (kit-less) rifle grenade by its name: the Urban Assault
/// M9 of the Rear Echelons fires `rear_echelon_m17_rifle_grenade_commander_mp` (20-35), the
/// Grenadiers `grenadier_kar_98k_rifle_grenade_mp` (15-30).
pub fn legacy_rifle_grenade_min_range(name: &str) -> f32 {
    if name.contains("M9") || name.contains("M17") {
        REAR_ECHELON_RIFLE_GRENADE_MIN_RANGE
    } else {
        crate::RIFLE_GRENADE_MIN_RANGE
    }
}

/// Retail `rear_echelon_m17_rifle_grenade_commander_mp` `range/min` (m).
pub const REAR_ECHELON_RIFLE_GRENADE_MIN_RANGE: f32 = 20.0;

fn legacy_rifle_grenadier(sq: &Squad) -> bool {
    crate::squad_grenade(sq.origin_faction, sq.role)
        .is_some_and(|g| g.payload == GrenadePayload::RifleGrenade)
}

fn is_main_barrage(a: &RetailAbilitySpec) -> bool {
    matches!(
        a.archetype,
        AbilityArchetype::BarrageHe
            | AbilityArchetype::BarrageRocket
            | AbilityArchetype::BarrageDelayedFuse
            | AbilityArchetype::Airburst
            | AbilityArchetype::BarrageCreeping
    )
}

/// Minimum range of a squad's legacy (kit-less) barrage (m): retail 82 mm / 81 mm mortars
/// 25, BM-13 rockets 50, the 120 mm mortar 25, ZiS-3 HE 15, howitzers 35.
pub fn legacy_barrage_min_range(role: SquadRole) -> f32 {
    match role {
        SquadRole::Mortar => 25.0,
        SquadRole::RocketArtillery => 50.0,
        SquadRole::AtGun => 15.0,
        _ => 0.0,
    }
}

// ---------------------------------------------------------------------------------------
// BUG-261: the AI fires its rocket artillery
// ---------------------------------------------------------------------------------------

/// Retail minimum range the AI keeps for a barrage (m): the Walking Stuka's
/// `walking_stuka_rocket_barrage_creeping_mp` refuses targets inside 20 m (m58 fire rule).
pub fn ai_barrage_min_range(role: SquadRole) -> f32 {
    if role == SquadRole::RocketArtillery {
        22.0
    } else {
        0.0
    }
}
