//! Where base buildings and field defenses may stand.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use crate::{*, SimWorld};

// ---- BUG-245: British emplacements stay in friendly territory -------------------------------

/// Where a construction may stand (retail `construction_ext` flags, BUG-245).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerritoryRule {
    /// No territory rule.
    Anywhere,
    /// `must_be_in_territory`: a sector the builder's team owns (slit trenches).
    Friendly,
    /// `must_be_in_supply_territory` (and for the Forward Assembly `must_be_in_territory`):
    /// a sector the team owns and keeps connected to its HQ.
    FriendlySupplied,
    /// `must_be_in_supply_territory` with `must_not_be_in_command_territory`: supplied, but
    /// outside every base sector of the team (emplaced guns).
    SuppliedOutsideBase,
    /// `must_be_in_command_territory`: the builder's own base sector (base buildings).
    OwnBase,
}

/// The territory rule of a field construction of `faction`, from each blueprint's live
/// `construction_ext` flags (patch 4.0.24336.0). Milestone 69 (BUG-281): every army has
/// rules, not only the British.
///
/// * Bunkers, fighting positions, the DShK nest and the forward headquarters
///   (`bunker_mp`, `bunker_westgerman_mp`, `fighting_position_mp`, `brit_forward_hq_mp`):
///   `must_be_in_supply_territory`.
/// * Emplaced guns (`pak43_88mm_at_gun_mp`, the British mortar pit, Bofors and 17-pounder):
///   supplied ground, and `must_not_be_in_command_territory`.
/// * Slit trenches (`slit_trench_german_mp`, `slit_trench_sapper_mp`): `must_be_in_territory`.
/// * Sandbags, wire, tank traps and mines go anywhere; caches stand on their own points.
pub fn defense_territory_rule(kind: crate::FieldDefenseKind) -> TerritoryRule {
    use crate::FieldDefenseKind as K;
    match kind {
        K::MortarPit | K::Bofors | K::SeventeenPounder | K::Pak43 => {
            TerritoryRule::SuppliedOutsideBase
        }
        K::Bunker => TerritoryRule::FriendlySupplied,
        K::SlitTrench => TerritoryRule::Friendly,
        _ => TerritoryRule::Anywhere,
    }
}

impl SimWorld {
    /// Whether `player_id` may place a `kind` at `(x, z)` by its territory rule (BUG-245).
    /// Render asks this to tint the placement ghost. Maps without territory allow it.
    pub fn field_defense_territory_ok(
        &self,
        player_id: crate::PlayerId,
        kind: crate::FieldDefenseKind,
        x: f32,
        z: f32,
    ) -> bool {
        self.field_defense_territory_block(player_id, kind, x, z)
            .is_none()
    }
}

/// How far from its centre (m) a `kind` must be off the ice: the pits and bunkers with their
/// whole floor, a mine, wire or sandbag piece with its middle.
fn defense_ice_reach_m(kind: crate::FieldDefenseKind) -> f32 {
    use crate::FieldDefenseKind as K;
    match kind {
        K::MortarPit | K::Bofors | K::SeventeenPounder | K::Pak43 | K::Bunker => 3.0,
        K::SlitTrench => 1.5,
        _ => 0.0,
    }
}

// ---- BUG-275 / BUG-281: where structures may stand ---------------------------------------

/// Why a structure may not stand somewhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerritoryBlock {
    /// A base building outside its owner's base sector.
    NotInBase,
    /// Not in friendly, connected territory.
    NotFriendly,
    /// An emplaced gun inside a base sector.
    InsideBase,
    /// On a frozen lake or river, whole, cracked or broken open.
    OnIce,
}

impl TerritoryBlock {
    /// The refusal the player reads at the cursor.
    pub fn text(self) -> &'static str {
        match self {
            Self::NotInBase => "Must be built inside base territory",
            Self::NotFriendly => "Must be built in friendly territory",
            Self::InsideBase => "Cannot be built inside base territory",
            Self::OnIce => "Cannot be built on ice",
        }
    }
}

/// The territory rule of a base building of `faction` (live `construction_ext`, patch
/// 4.0.24336.0). Every Soviet, Wehrmacht and US Forces production building sets
/// `must_be_in_command_territory`. OKW headquarters trucks (`infantry_support_mp`,
/// `light_armor_support_mp`, `heavy_armor_support_mp`) need only connected friendly ground.
/// The British posts are raised beside the HQ by research.
pub fn base_building_rule(faction: Faction) -> base::base_territory::TerritoryRule {
    match faction {
        Faction::Okw => base::base_territory::TerritoryRule::FriendlySupplied,
        Faction::Soviet | Faction::Wehrmacht | Faction::UsForces | Faction::British => {
            base::base_territory::TerritoryRule::OwnBase
        }
    }
}

impl SimWorld {
    /// Why `rule` keeps `player_id` from building at `(x, z)`, or `None`.
    pub(crate) fn territory_block(
        &self,
        player_id: PlayerId,
        rule: base::base_territory::TerritoryRule,
        x: f32,
        z: f32,
    ) -> Option<TerritoryBlock> {
        use base::base_territory::TerritoryRule as R;
        let Some(p) = self.players.get(player_id as usize) else {
            return Some(TerritoryBlock::NotFriendly);
        };
        match rule {
            R::Anywhere => None,
            R::OwnBase => {
                (!self.point_in_player_base(player_id, x, z)).then_some(TerritoryBlock::NotInBase)
            }
            R::Friendly | R::FriendlySupplied | R::SuppliedOutsideBase => {
                let terr = self.map.territory.as_ref()?;
                let sector = terr.sector_at_world(x, z, self.playable_width, self.playable_height);
                if sector == 0 {
                    return None;
                }
                let friendly = self.sector_owner(sector) == Some(p.team)
                    && (rule == R::Friendly || self.is_sector_supplied(p.team, sector));
                if !friendly {
                    Some(TerritoryBlock::NotFriendly)
                } else if rule == R::SuppliedOutsideBase
                    && self.point_in_hq_sector(x, z, Some(p.team))
                {
                    Some(TerritoryBlock::InsideBase)
                } else {
                    None
                }
            }
        }
    }

    /// Whether `(x, z)` lies in `player_id`'s own base: the sector its HQ stands in, or
    /// within [`HQ_SECTOR_FALLBACK_RADIUS_M`] of the HQ on a map without territory.
    pub fn point_in_player_base(&self, player_id: PlayerId, x: f32, z: f32) -> bool {
        let Some(p) = self.players.get(player_id as usize) else {
            return false;
        };
        let (pw, ph) = (self.playable_width, self.playable_height);
        let sectors = self.map.territory.as_ref().map(|t| {
            (
                t.sector_at_world(p.hq_x, p.hq_z, pw, ph),
                t.sector_at_world(x, z, pw, ph),
            )
        });
        match sectors {
            Some((hq, here)) if hq != 0 => hq == here,
            _ => {
                dist_sq(x, z, p.hq_x, p.hq_z)
                    <= HQ_SECTOR_FALLBACK_RADIUS_M * HQ_SECTOR_FALLBACK_RADIUS_M
            }
        }
    }

    /// BUG-275: why `player_id` may not place a base building (Barracks, Support Armory,
    /// Light / Heavy Mechanized, or an OKW headquarters truck) at `(x, z)`, or `None`.
    pub fn base_building_territory_block(
        &self,
        player_id: PlayerId,
        x: f32,
        z: f32,
    ) -> Option<TerritoryBlock> {
        let faction = self.players.get(player_id as usize)?.faction;
        if self.site_on_ice(x, z, 0.0) {
            return Some(TerritoryBlock::OnIce);
        }
        self.territory_block(player_id, base_building_rule(faction), x, z)
    }

    /// BUG-275: whether `player_id` may place base building `kind` at `(x, z)`: inside its
    /// own base (OKW trucks: connected friendly ground) and clear of everything else. The
    /// order and the placement ghost ask the same question.
    pub fn base_building_placement_ok(
        &self,
        player_id: PlayerId,
        kind: BuildingKind,
        x: f32,
        z: f32,
    ) -> bool {
        self.base_building_territory_block(player_id, x, z)
            .is_none()
            && self.can_place_building(x, z, kind)
    }

    /// A legal site for base building `kind` inside `player_id`'s starting base: clear of
    /// cliffs, the map edge, water and props, and on ground a builder (an OKW truck, for
    /// that army) can walk to from the HQ.
    pub fn base_structure_site(
        &self,
        player_id: PlayerId,
        kind: BuildingKind,
    ) -> Option<(f32, f32)> {
        let sites = self.base_structure_sites(player_id, &[kind]);
        sites.into_iter().next().flatten()
    }

    /// [`Self::base_structure_site`] for several buildings, sharing one walk from the HQ.
    pub fn base_structure_sites(
        &self,
        player_id: PlayerId,
        kinds: &[BuildingKind],
    ) -> Vec<Option<(f32, f32)>> {
        let Some(p) = self.players.get(player_id as usize) else {
            return vec![None; kinds.len()];
        };
        let (hx, hz) = (p.hq_x, p.hq_z);
        let foot = self.nav.reach_from_for(hx, hz, NavAgent::Infantry);
        let truck = (p.faction == Faction::Okw)
            .then(|| self.nav.reach_from_for(hx, hz, NavAgent::LightTracked));
        self.base_sites_in_reach(player_id, kinds, &foot, truck.as_ref())
    }

    /// [`Self::base_structure_sites`] on reaches the caller already walked from this HQ.
    pub(crate) fn base_sites_in_reach(
        &self,
        player_id: PlayerId,
        kinds: &[BuildingKind],
        foot: &NavReach,
        truck: Option<&NavReach>,
    ) -> Vec<Option<(f32, f32)>> {
        let Some(p) = self.players.get(player_id as usize) else {
            return vec![None; kinds.len()];
        };
        let (hx, hz) = (p.hq_x, p.hq_z);
        let okw = p.faction == Faction::Okw;
        let half = (self.playable_width * 0.5, self.playable_height * 0.5);
        let near: Vec<PlacementObstacle> = self
            .placement_obstacles()
            .into_iter()
            .filter(|o| {
                let (dx, dz) = (o.x - hx, o.z - hz);
                dx * dx + dz * dz < 80.0 * 80.0
            })
            .collect();
        let mut found = vec![None; kinds.len()];
        let mut open: Vec<usize> = (0..kinds.len()).collect();
        for ring in 0..24 {
            if open.is_empty() {
                break;
            }
            let radius = 14.0 + ring as f32 * 2.5;
            let spots = ((radius * std::f32::consts::TAU / 6.0).round() as usize).clamp(12, 72);
            for k in 0..spots {
                let ang = k as f32 * std::f32::consts::TAU / spots as f32;
                let (x, z) = (hx + ang.pcos() * radius, hz + ang.psin() * radius);
                if !self.point_in_player_base(player_id, x, z) || !foot.contains(x, z) {
                    continue;
                }
                if self.map.is_underwater(x, z, 0.25) {
                    continue;
                }
                if okw
                    && !truck.is_some_and(|reach| {
                        reach.contains(x, z)
                            && !self.nav.is_blocked_world_for(x, z, NavAgent::LightTracked)
                    })
                {
                    continue;
                }
                open.retain(|&i| {
                    let kind = kinds[i];
                    let clear = protocol::placement_is_clear(
                        x,
                        z,
                        building_obstacle_radius(kind),
                        half,
                        &near,
                    ) && self.build_site_ground_clear(x, z, kind)
                        && !self.build_site_obstructed(x, z, kind);
                    if clear {
                        found[i] = Some((x, z));
                    }
                    !clear
                });
                if open.is_empty() {
                    break;
                }
            }
        }
        if !open.is_empty() {
            for gz in -14i32..=14 {
                if open.is_empty() {
                    break;
                }
                for gx in -14i32..=14 {
                    let (x, z) = (hx + gx as f32 * 4.0, hz + gz as f32 * 4.0);
                    if !self.point_in_player_base(player_id, x, z)
                        || !foot.contains(x, z)
                        || self.map.is_underwater(x, z, 0.25)
                    {
                        continue;
                    }
                    if okw
                        && !truck.is_some_and(|reach| {
                            reach.contains(x, z)
                                && !self.nav.is_blocked_world_for(x, z, NavAgent::LightTracked)
                        })
                    {
                        continue;
                    }
                    open.retain(|&i| {
                        let kind = kinds[i];
                        let clear = protocol::placement_is_clear(
                            x,
                            z,
                            building_obstacle_radius(kind),
                            half,
                            &near,
                        ) && self.build_site_ground_clear(x, z, kind)
                            && !self.build_site_obstructed(x, z, kind);
                        if clear {
                            found[i] = Some((x, z));
                        }
                        !clear
                    });
                }
            }
        }
        found
    }

    /// Why `player_id` may not place a `kind` at `(x, z)` by its territory rule, or `None`.
    ///
    /// Nothing is built on ice: retail names `icywater` under `construction_ext/materials` of
    /// the bunkers, trenches, emplacements, wire, sandbags, tank traps and mines. A resource
    /// cache goes on its strategic point, wherever that lies (`check_terrain` false).
    pub fn field_defense_territory_block(
        &self,
        player_id: PlayerId,
        kind: FieldDefenseKind,
        x: f32,
        z: f32,
    ) -> Option<TerritoryBlock> {
        if !kind.is_resource_cache() && self.site_on_ice(x, z, defense_ice_reach_m(kind)) {
            return Some(TerritoryBlock::OnIce);
        }
        self.territory_block(player_id, base::base_territory::defense_territory_rule(kind), x, z)
    }

    /// The AI's candidate building sites that fall outside `player_id`'s base or onto a wall
    /// or tree (BUG-549) ([`PlayerObservation::sites_outside_base`]). Empty for armies whose
    /// buildings are not tied to the base sector.
    pub(crate) fn sites_outside_base(&self, player_id: PlayerId) -> Vec<(f32, f32)> {
        let Some(p) = self.players.get(player_id as usize) else {
            return Vec::new();
        };
        if !matches!(p.faction, Faction::Soviet | Faction::Wehrmacht) {
            return Vec::new();
        }
        ai::structure_site_candidates((p.hq_x, p.hq_z), p.team, player_id)
            .into_iter()
            .filter(|&(x, z)| {
                !self.point_in_player_base(player_id, x, z)
                    || self.build_site_obstructed(x, z, BuildingKind::Barracks)
            })
            .collect()
    }
}

/// A clear spot for base building `kind` inside `player_id`'s base (tests).
#[cfg(test)]
pub(crate) fn base_site(w: &SimWorld, player_id: PlayerId, kind: BuildingKind) -> (f32, f32) {
    let p = &w.players[player_id as usize];
    for ring in 3..9 {
        for k in 0..16 {
            let (a, r) = (k as f32 * std::f32::consts::TAU / 16.0, ring as f32 * 4.0);
            let (x, z) = (p.hq_x + a.pcos() * r, p.hq_z + a.psin() * r);
            if w.base_building_placement_ok(player_id, kind, x, z) {
                return (x, z);
            }
        }
    }
    panic!("no {kind:?} site in player {player_id}'s base");
}
