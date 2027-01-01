//! Sight of points, buildings, caches and emplacements.
//!
//! - Static vision sources (owned points, base buildings, caches and emplacements, aircraft
//!   and burning tripwire flares) count in [`SimWorld::is_point_visible_to_team`] exactly as
//!   they lift the renderer's fog, so an enemy standing in revealed fog is always shown.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use crate::{dist_sq, SimWorld, TeamId};
use crate::protocol::{FieldDefense, FieldDefenseKind};

// ---------------------------------------------------------------------------------------
// 13. Vision parity
// ---------------------------------------------------------------------------------------

/// Sight around a player's headquarters (m): retail `sight_ext/sight_package/outer_radius`
/// of every army's HQ (`german_hq_mp`, `hq_mp`, `west_german_hq_mp`, `rifle_command_mp`,
/// `british_hq_truck_mp`): 35.
pub const HQ_VISION_M: f32 = 35.0;
/// Sight around any other base building (m): retail 35 (`barracks_mp`, `tank_depot_mp`,
/// `armor_command_mp`, ...).
pub const BUILDING_VISION_M: f32 = 35.0;
/// Sight around a territory point the team owns (m): retail `territory_point_command`,
/// `territory_fuel_point_mp` and `victory_point` 5.
pub const POINT_VISION_M: f32 = 5.0;
/// Sight around a finished munitions or fuel cache (m): retail `fuel_post_german_mp`,
/// `observation_post_*_mp` 10.
pub const CACHE_VISION_M: f32 = 10.0;
/// Sight around a finished weapon emplacement or bunker (m): retail `bunker_mp`,
/// `brit_17_pounder_pit_mp`, `brit_bofors_40mm_autocannon_mp`, `pak43_88mm_at_gun_mp` 35.
pub const EMPLACEMENT_VISION_M: f32 = 35.0;
/// Sight around a machine-gun nest (m): retail `machine_gun_nest_mp` 45.
pub const MG_NEST_VISION_M: f32 = 45.0;
/// Sight around the British 3-inch mortar emplacement (m): retail
/// `brit_3_inch_mortar_emplacement` 10 (it fires on what others spot).
pub const MORTAR_EMPLACEMENT_VISION_M: f32 = 10.0;

/// Sight radius (m) of a finished field defense of `kind` that no retail file was read for, if
/// it has any.
pub fn field_defense_vision_m(kind: FieldDefenseKind) -> Option<f32> {
    match kind {
        FieldDefenseKind::FuelCache | FieldDefenseKind::MunitionsCache => Some(CACHE_VISION_M),
        FieldDefenseKind::MortarPit => Some(MORTAR_EMPLACEMENT_VISION_M),
        k if k.is_weapon_emplacement() => Some(EMPLACEMENT_VISION_M),
        _ => None,
    }
}

impl SimWorld {
    /// Sight radius (m) a finished field defense gives its team, if any: its own file's, and
    /// what its bunker upgrade adds. A US Forces fighting position sees 10 m until it has its
    /// machine gun.
    pub fn defense_vision_m(&self, d: &FieldDefense) -> Option<f32> {
        let kind = field_defense_vision_m(d.kind)?;
        let own = self.defense_card(d).map_or(kind, |c| c.sight_m);
        Some(own + crate::base::bunker_upgrades::upgrade_sight_m(d))
    }

    /// Whether one of `team`'s static sight sources sees `(x, z)`: its base buildings, the
    /// points it owns, its finished caches and emplacements, its aircraft and its burning
    /// tripwire flares. These are the circles the renderer's fog shroud clears, so sim
    /// visibility and the fog agree. Ground sources stop at intact heavy hedgerows; the
    /// air-dropped ones (aircraft, flares) do not.
    pub fn static_vision_reaches(&self, team: TeamId, x: f32, z: f32) -> bool {
        let ground = |sx: f32, sz: f32, r: f32| {
            dist_sq(sx, sz, x, z) <= r * r && !self.terrain_blocks_sight(sx, sz, x, z)
        };
        self.buildings
            .iter()
            .any(|b| b.team == team && ground(b.x, b.z, self.building_sight_m(b)))
            || self
                .points
                .iter()
                .any(|p| p.owner_team == Some(team) && ground(p.x, p.z, POINT_VISION_M))
            || self.field_defenses.iter().any(|d| {
                d.team == team
                    && !d.destroyed
                    && d.build_progress >= 0.999
                    && self.defense_vision_m(d).is_some_and(|r| ground(d.x, d.z, r))
            })
            || self.active_aircraft.iter().any(|a| {
                let (fx, fz) = (a.yaw.psin(), a.yaw.pcos());
                let (cx, cz) = (
                    a.x + fx * crate::SMOKE_PLANE_SIGHT_AHEAD_M,
                    a.z + fz * crate::SMOKE_PLANE_SIGHT_AHEAD_M,
                );
                a.team == team && dist_sq(cx, cz, x, z) <= a.sight_radius_m * a.sight_radius_m
            })
            || self.tripwire_flares.iter().any(|f| {
                f.team == team
                    && f.burning_secs.is_some_and(|left| left > 0.0)
                    && dist_sq(f.x, f.z, x, z)
                        <= crate::TRIPWIRE_FLARE_REVEAL_RADIUS_M
                            * crate::TRIPWIRE_FLARE_REVEAL_RADIUS_M
            })
    }
}
