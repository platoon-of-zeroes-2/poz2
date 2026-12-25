//! Fuel and munitions caches on strategic points.
//!
//! - Fuel and munitions caches on friendly strategic points ([`FieldDefenseKind::FuelCache`],
//!   [`FieldDefenseKind::MunitionsCache`]): income for the team, and the point cannot be
//!   captured while a hostile cache stands on it.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{*, PointKind, SimWorld};
use crate::protocol::FieldDefenseKind;
use crate::stats::WeaponStats;

// ---------------------------------------------------------------------------------------
// Retail values
// ---------------------------------------------------------------------------------------

/// Cache price: every cache `ebps` (`observation_post_fuel_mp`, `fuel_post_german_mp`,
/// `observation_post_*_aef_mp`, `observation_post_*_british_mp`, ...)
/// `cost_ext/time_cost/cost/manpower` 250.
pub const RESOURCE_CACHE_COST_MP: f32 = 250.0;
/// Cache build time: `cost_ext/time_cost/time_seconds` 80.
pub const RESOURCE_CACHE_BUILD_SECS: f32 = 80.0;
/// Cache hit points: `health_ext/hitpoints` 500.
pub const RESOURCE_CACHE_HP: f32 = 500.0;
/// A cache under construction takes double damage (`action_apply_ext` x2); finishing it halves
/// that again (`received_damage_modifier` x0.5), back to normal (BUG-288: it was read as half).
pub const RESOURCE_CACHE_BUILT_DAMAGE_MULT: f32 = 1.0;
pub const RESOURCE_CACHE_UNBUILT_DAMAGE_MULT: f32 = 2.0;
/// Fuel cache income: `fuel_resource_per_tick_modifier` +0.00625 per 8 Hz tick = 3 / min
/// (UCS: "Generates an additional 3 Fuel per minute"). Paid to the owning player.
pub const FUEL_CACHE_FUEL_PER_MIN: f32 = 3.0;
/// Munitions cache income: `munition_resource_per_tick_modifier` +0.010416 per tick = 5 / min.
pub const MUNITIONS_CACHE_MUN_PER_MIN: f32 = 5.0;
/// A cache order snaps to a capture point within this distance of the click (m): retail
/// `construction_ext/must_be_on` snaps the cache onto the territory flag.
pub const RESOURCE_CACHE_SNAP_M: f32 = 12.0;

/// Whether `kind` is one of the two cache kinds.
pub fn is_resource_cache(kind: FieldDefenseKind) -> bool {
    matches!(
        kind,
        FieldDefenseKind::FuelCache | FieldDefenseKind::MunitionsCache
    )
}

/// Why a cache cannot go where it was ordered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheSiteBlock {
    /// No capture point near the click.
    NoPoint,
    /// The point is a victory point.
    VictoryPoint,
    /// The point is a fuel or munitions resource point: caches go on standard strategic
    /// points only (Milestone 26 playtest rule).
    ResourcePoint,
    /// The team does not own the point.
    NotOwned,
    /// The point's sector is cut off from supply (`must_be_in_supply_territory`).
    NotSupplied,
    /// A cache already stands on the point.
    Occupied,
}

impl CacheSiteBlock {
    /// Ticker text at the refused click.
    pub fn ticker_text(self) -> &'static str {
        match self {
            Self::NoPoint => "BUILD ON A CAPTURED POINT!",
            Self::VictoryPoint => "NOT ON A VICTORY POINT!",
            Self::ResourcePoint => "ONLY ON A STRATEGIC POINT!",
            Self::NotOwned => "POINT MUST BE YOURS!",
            Self::NotSupplied => "POINT MUST BE IN SUPPLY!",
            Self::Occupied => "POINT ALREADY HAS A CACHE!",
        }
    }
}

impl SimWorld {
    // -----------------------------------------------------------------------------------
    // 1. Resource caches
    // -----------------------------------------------------------------------------------

    /// The capture point (index into [`SimWorld::points`]) a cache ordered at `(x, z)` by
    /// `team` snaps to: the nearest point within [`RESOURCE_CACHE_SNAP_M`] that is a
    /// standard strategic point the team owns in supplied territory, with no cache on it
    /// yet (`must_be_on`, `must_be_in_territory`, `must_be_in_supply_territory`). Victory
    /// points, fuel points and munitions points are all refused (Milestone 26 playtest
    /// rule): a cache only ever stands on a [`PointKind::Strategic`] point.
    pub fn cache_site(&self, team: TeamId, x: f32, z: f32) -> Result<usize, CacheSiteBlock> {
        let (idx, pt) = self
            .points
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                dist_sq(p.x, p.z, x, z) <= RESOURCE_CACHE_SNAP_M * RESOURCE_CACHE_SNAP_M
            })
            .min_by(|a, b| dist_sq(a.1.x, a.1.z, x, z).total_cmp(&dist_sq(b.1.x, b.1.z, x, z)))
            .ok_or(CacheSiteBlock::NoPoint)?;
        match pt.kind {
            PointKind::Strategic => {}
            PointKind::Victory => return Err(CacheSiteBlock::VictoryPoint),
            PointKind::Fuel | PointKind::Munition => return Err(CacheSiteBlock::ResourcePoint),
        }
        if pt.owner_team != Some(team) {
            return Err(CacheSiteBlock::NotOwned);
        }
        if !self.is_sector_supplied(team, pt.sector_id) {
            return Err(CacheSiteBlock::NotSupplied);
        }
        let occupied = self
            .field_defenses
            .iter()
            .any(|d| !d.destroyed && is_resource_cache(d.kind) && d.point_index == Some(idx));
        if occupied {
            return Err(CacheSiteBlock::Occupied);
        }
        Ok(idx)
    }

    /// Finished, standing caches of `player_id` whose point its team holds in supplied
    /// territory: `(fuel, munitions)` per minute they add to that player's income (retail
    /// applies the income modifier to the cache entity, paid to its owner).
    pub fn cache_income_per_min(&self, player_id: PlayerId) -> (f32, f32) {
        let mut out = (0.0f32, 0.0f32);
        for d in &self.field_defenses {
            if d.destroyed
                || d.owner != player_id
                || d.build_progress < 0.999
                || !is_resource_cache(d.kind)
            {
                continue;
            }
            let Some(pt) = d.point_index.and_then(|i| self.points.get(i)) else {
                continue;
            };
            let team = d.team;
            if pt.owner_team != Some(team) || !self.is_sector_supplied(team, pt.sector_id) {
                continue;
            }
            match d.kind {
                FieldDefenseKind::FuelCache => out.0 += FUEL_CACHE_FUEL_PER_MIN,
                FieldDefenseKind::MunitionsCache => out.1 += MUNITIONS_CACHE_MUN_PER_MIN,
                _ => {}
            }
        }
        out
    }

    /// For every capture point, the team whose finished, standing cache guards it: the other
    /// team cannot capture or decap that point until the cache is destroyed.
    pub fn cache_guards(&self) -> Vec<Option<TeamId>> {
        let mut guards = vec![None; self.points.len()];
        for d in &self.field_defenses {
            if d.destroyed || d.build_progress < 0.999 || !is_resource_cache(d.kind) {
                continue;
            }
            if let Some(g) = d.point_index.and_then(|i| guards.get_mut(i)) {
                *g = Some(d.team);
            }
        }
        guards
    }
}

// ---------------------------------------------------------------------------------------
// 15. Caches and demolition charges
// ---------------------------------------------------------------------------------------

/// Armor a resource cache gains when finished (retail cache `ebps` completion action
/// `armor_modifier` addition 9, alongside `received_damage_modifier` x0.5). Unbuilt caches
/// have armor 0.
pub const RESOURCE_CACHE_BUILT_ARMOR: f32 = 9.0;

impl SimWorld {
    /// Share of `weapon`'s shots at `dist` that get through the field defense `id`'s armor
    /// ([`Self::defense_target`]).
    pub fn field_defense_pen_mult(&self, id: u32, weapon: &WeaponStats, dist: f32) -> f32 {
        self.defense_target(id).map_or(1.0, |t| {
            crate::penetration_ratio(weapon.interp_penetration(dist), t.armor)
        })
    }
}

// ---- BUG-232: British caches on the Infantry Section ----------------------------------------

/// Constructions the hub moved to another builder against the archive, by JD's call
/// (BUG-232): the British munitions and fuel caches are on `sapper_squad_mp`'s retail menu
/// (ui 31 / 32) and the sim puts them on the Infantry Section (`tommy_squad_mp`).
/// `(ebp, retail builder, sim builder)`.
pub const MOVED_CONSTRUCTIONS: &[(&str, &str, &str)] = &[
    (
        "observation_post_munition_british_mp",
        "sapper_squad_mp",
        "tommy_squad_mp",
    ),
    (
        "observation_post_fuel_british_mp",
        "sapper_squad_mp",
        "tommy_squad_mp",
    ),
];

/// The Infantry Section's own two retail caches: the same buildings as the Sappers' that
/// [`MOVED_CONSTRUCTIONS`] already puts on its menu.
pub const SECTION_CACHES: [&str; 2] = ["observation_post_munition_mp", "observation_post_fuel_mp"];
