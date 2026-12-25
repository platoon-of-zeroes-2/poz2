//! Milestone 69: base-territory placement, bunker upgrades and autocannon shells.
use super::*;
use crate::m25_constructions::{FLAK_EMPLACEMENT_DAMAGE, FLAK_EMPLACEMENT_RANGE_M};

/// One shell burst of a gun this tick (BUG-279).
#[derive(Debug, Clone)]
pub(crate) struct CannonBlast {
    /// Impact point.
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    /// Blast damage before the weapon's `area_effect.damage` bands.
    pub damage: f32,
    /// Damage to a house or other structure in the blast.
    pub structure: f32,
    pub source: DamageSource,
    /// The squad the shell struck and the shell's own damage on that soldier.
    pub direct: Option<(SquadId, f32)>,
    /// Only the first round of a burst lays the weapon's suppression with its blast.
    pub suppresses: bool,
    /// The gun that fired when it is not the squad's primary weapon (Milestone 72, BUG-347):
    /// a vehicle's secondary cannon or close-defence grenade bursts with its own profile.
    pub gun: Option<Box<stats::WeaponStats>>,
}

/// `(accuracy, damage)` multipliers on `weapon`'s fire that come from the target itself:
/// retreat (x0.4), its veterancy, the weapon's `target_suppressed` / `target_pinned` rows
/// and its `target_type_table` infantry row.
pub(crate) fn received_fire_mods(target: &Squad, weapon: &stats::WeaponStats) -> (f32, f32) {
    let vet = target.vet_mods();
    let moving = target.cur_speed > 0.4 || target.target_pos.is_some();
    let mut acc = vet.received_accuracy_mult
        * if moving {
            vet.moving_received_accuracy_mult
        } else {
            1.0
        };
    let mut dmg = vet.received_damage_mult;
    if target.retreating {
        acc *= crate::m86::retreat_received_accuracy(target);
    }
    if target.role.is_infantry() {
        acc *= weapon.infantry_acc_mult;
        dmg *= weapon.infantry_dmg_mult;
        if !target.retreating {
            let (a, d) = m35::target_suppression_mods(weapon, target.suppression_state());
            acc *= a * m35::pinned_too_long_mult(target);
            dmg *= d;
        }
    }
    (acc, dmg)
}

/// How far `target` walks while a shell is in the air for `secs`.
pub(crate) fn walked_during_flight(target: &Squad, secs: f32) -> (f32, f32) {
    let d = target.cur_speed.max(0.0) * secs.clamp(0.0, 2.0);
    (target.facing_yaw.sin() * d, target.facing_yaw.cos() * d)
}

/// Average seconds between Bofors rounds: three bursts of 3.25 s at 2 rounds/s with
/// `0.125 + 0.375` s of aim and cooldown each, then a 1 s reload.
pub(crate) const BOFORS_ROUND_SECS: f32 = 0.61;

/// A gun that belongs to a building or emplacement, from its live weapon file:
/// `acc` and `pen` at near / mid / far `ranges`, an even blast of `aoe_radius`, the shared
/// 7.5 degree scatter cone and the shared cover rows (x0.5 accuracy in any cover, half
/// damage in heavy).
#[allow(clippy::too_many_arguments)]
fn structure_gun(
    name: &str,
    damage: f32,
    ranges: [f32; 3],
    acc: [f32; 3],
    pen: [f32; 3],
    aoe_radius: f32,
    scatter_max: f32,
    suppression: f32,
) -> stats::WeaponStats {
    let mut w = stats::WeaponStats {
        name: name.to_string(),
        damage,
        range_near: ranges[0],
        range_mid: ranges[1],
        range_far: ranges[2],
        acc_near: acc[0],
        acc_mid: acc[1],
        acc_far: acc[2],
        pen_near: pen[0],
        pen_mid: pen[1],
        pen_far: pen[2],
        aoe_radius,
        suppression_per_shot: suppression,
        is_cannon: true,
        scatter_angle_deg: 7.5,
        scatter_distance_ratio: 1.0,
        scatter_distance_max: scatter_max,
        // `flak_shell_20mm_mp` / `flak_37mm_shell_mp` fly at 75 m/s.
        projectile_speed: 75.0,
        target_suppressed_acc_mult: 0.5,
        target_pinned_acc_mult: 0.25,
        target_suppressed_supp_mult: 0.5,
        target_pinned_supp_mult: 0.1,
        ..Default::default()
    };
    w.aoe = stats::AoeProfile {
        near_frac: 1.0,
        mid_frac: 1.0,
        far_frac: 1.0,
        mid_mult: 1.0,
        far_mult: 1.0,
        max_members: -1,
        near_mult: 1.0,
    };
    w.cover_table.heavy = stats::CoverMods::new(0.5, 0.5, 0.1);
    w.cover_table.light = stats::CoverMods::new(0.5, 1.0, 0.5);
    w.cover_table.negative = stats::CoverMods::new(1.25, 1.25, 1.5);
    w
}

/// British Bofors emplacement: live `bofor_emplacement_40mm_autocannon`.
pub(crate) fn bofors_gun() -> stats::WeaponStats {
    let mut w = structure_gun(
        "40mm Bofors",
        30.0,
        [0.0, 22.5, 45.0],
        [0.775, 0.46, 0.36],
        [30.0, 25.0, 20.0],
        1.5,
        5.15,
        0.15,
    );
    w.cover_table.heavy = stats::CoverMods::new(0.5, 0.5, 0.5);
    w.cover_table.light = stats::CoverMods::new(0.5, 1.0, 1.0);
    w.cover_table.garrison = stats::CoverMods::new(0.4, 0.2, 0.0);
    w.target_suppressed_supp_mult = 1.0;
    w
}

/// OKW Schwerer Panzer Headquarters flak: live `base_building_flak_20mm_flak38` (its range
/// bands are unset, so near / mid / far fall at the engine defaults).
pub(crate) fn okw_hq_flak_gun() -> stats::WeaponStats {
    let mut w = structure_gun(
        "2 cm Flak 38",
        40.0,
        [-1.0, -1.0, OKW_HQ_FLAK_RANGE_M],
        [0.82, 0.715, 0.63],
        [45.0; 3],
        1.0,
        4.15,
        0.3,
    );
    w.cover_table.garrison = stats::CoverMods::new(0.4, 0.25, 0.0);
    w
}

/// OKW buildable Flak Emplacement: live `flak_emplacement_20mm`.
pub(crate) fn flak_emplacement_gun() -> stats::WeaponStats {
    let mut w = structure_gun(
        "2 cm Flak Emplacement",
        FLAK_EMPLACEMENT_DAMAGE,
        [3.0, 24.0, FLAK_EMPLACEMENT_RANGE_M],
        [0.775, 0.56, 0.46],
        [30.0; 3],
        1.0,
        4.15,
        0.3,
    );
    w.cover_table.garrison = stats::CoverMods::new(0.5, 0.35, 0.0);
    w
}

impl SimWorld {
    /// Fire `rounds` shells of a building's or emplacement's `gun` at squad `tid`, by the
    /// same rules as a vehicle's autocannon: each round rolls the gun's accuracy against the
    /// squad's size, cover and state, strikes one soldier or bursts in the scatter cone
    /// around him. Returns whether any round hit and penetrated.
    pub(crate) fn fire_structure_gun(
        &mut self,
        gun: &stats::WeaponStats,
        rounds: u32,
        from: (f32, f32),
        tid: SquadId,
        source: &DamageSource,
    ) -> (bool, bool) {
        let Some(target) = self.squads.get(&tid).cloned() else {
            return (false, false);
        };
        let dist = dist_sq(from.0, from.1, target.x, target.z).sqrt();
        let garrisoned = target.garrisoned_in.is_some();
        let (cover, negative) = self.effective_cover_against(&target, from.0, from.1);
        let (cov_acc, cov_dmg, cov_supp) = gun.received_cover_mods_on(garrisoned, cover, negative);
        let (recv_acc, recv_dmg) = received_fire_mods(&target, gun);
        let hit_chance =
            gun.interp_accuracy(dist) * target.target_size.max(0.5) * cov_acc * recv_acc;
        let soft = !target.role.is_vehicle();
        let armor = if is_rear_armor_hit(from.0, from.1, target.x, target.z, target.facing_yaw) {
            target.armor_rear
        } else {
            target.armor_front
        };
        let pen_chance = penetration_ratio(gun.interp_penetration(dist), armor);
        if soft {
            let supp = m52_suppression::burst_suppression_on(
                &target,
                gun,
                gun.suppression_per_shot * cov_supp,
                rounds,
            );
            let tick = self.tick;
            if let Some(sq) = self.squads.get_mut(&tid) {
                sq.receive_suppression(supp, tick);
            }
        }
        let roll = self.next_rand_f32();
        let aimed_at = model_world_pos(&target, focused_hit_model_index(&target.model_hps, roll));
        let (mut any_hit, mut any_pen) = (false, false);
        for _ in 0..rounds {
            let hit = self.next_rand_f32() <= hit_chance;
            let penetrated = hit && (soft || shot_penetrates(self.next_rand_f32(), pen_chance));
            any_hit |= hit;
            any_pen |= penetrated;
            let direct = gun.damage * cov_dmg * recv_dmg;
            if hit && (!soft || garrisoned) {
                // Armour and walls: the shell's own damage, no splash.
                if penetrated && self.hurt_and_record(tid, direct / target.m86.work_damage, source) {
                    self.cleanup_dead_squads(vec![tid]);
                }
                continue;
            }
            let (x, z) = if hit {
                aimed_at
            } else {
                let (u_lat, u_depth) = (self.next_rand_f32(), self.next_rand_f32());
                let (sx, sz) = gun
                    .scatter_point(from.0, from.1, aimed_at.0, aimed_at.1, u_lat, u_depth)
                    .unwrap_or(aimed_at);
                let (lx, lz) = walked_during_flight(&target, gun.flight_secs(dist));
                (sx - lx, sz - lz)
            };
            self.apply_aoe_blast_hit(
                x,
                z,
                gun.aoe_radius,
                gun.damage,
                0.0,
                Some(source),
                gun.damage * GARRISON_EXPLOSIVE_MULT,
                gun.aoe,
                hit.then_some((tid, direct)),
            );
        }
        (any_hit, any_pen)
    }
}

// ---- BUG-276 / BUG-282: bunkers and emplacements from the live builder menus --------------

impl SimWorld {
    /// The bunker or emplacement of `kind` on builder `sbps`'s retail menu: `bunker_mp`,
    /// `fighting_position_mp`, the British pits, the PaK 43. A howitzer site, a bunker that
    /// comes with its MG and the lighter works (wire, sandbags, traps, mines) are not.
    pub(crate) fn emplacement_row(
        &self,
        sbps: &str,
        kind: FieldDefenseKind,
    ) -> Option<&m25_constructions::RetailConstructionRow> {
        use m25_constructions::ConstructionRuntime as R;
        if !kind.is_weapon_emplacement() {
            return None;
        }
        self.stats.retail_constructions.iter().find(|r| {
            r.builder_sbps == sbps
                && m42::howitzer_emplacement_squad(&r.spec.ebp).is_none()
                && match construction_runtime(&r.spec.ebp) {
                    R::Field(k) => k == kind,
                    R::Bunker {
                        mg: false,
                        reinforce_m,
                    } => kind == FieldDefenseKind::Bunker && reinforce_m <= 0.0,
                    _ => false,
                }
        })
    }

    /// The construction squad `squad_id` raises for a `kind` order and whether its
    /// requirements are met ([`Self::emplacement_row`] of the squad's own menu, or of its
    /// army's engineers for an engineer without one).
    pub fn squad_emplacement_row(
        &self,
        squad_id: SquadId,
        kind: FieldDefenseKind,
    ) -> Option<(String, bool)> {
        let sq = self.squads.get(&squad_id)?;
        let p = self.players.get(sq.owner as usize)?;
        let engineers = || {
            (sq.role == SquadRole::Pioneer)
                .then(|| {
                    self.emplacement_row(m25_constructions::retail_builder_sbps(p.faction), kind)
                })
                .flatten()
        };
        let row = self
            .emplacement_row(&sq.retail_squad, kind)
            .or_else(engineers)?;
        Some((
            row.spec.ebp.clone(),
            self.retail_construction_unlocked(sq.owner, &row.spec),
        ))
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
}

impl TerritoryBlock {
    /// The refusal the player reads at the cursor.
    pub fn text(self) -> &'static str {
        match self {
            Self::NotInBase => "Must be built inside base territory",
            Self::NotFriendly => "Must be built in friendly territory",
            Self::InsideBase => "Cannot be built inside base territory",
        }
    }
}

/// The territory rule of a base building of `faction` (live `construction_ext`, patch
/// 4.0.24336.0). Every Soviet, Wehrmacht and US Forces production building sets
/// `must_be_in_command_territory`. OKW headquarters trucks (`infantry_support_mp`,
/// `light_armor_support_mp`, `heavy_armor_support_mp`) need only connected friendly ground.
/// The British posts are raised beside the HQ by research.
pub fn base_building_rule(faction: Faction) -> m66::TerritoryRule {
    match faction {
        Faction::Okw => m66::TerritoryRule::FriendlySupplied,
        Faction::Soviet | Faction::Wehrmacht | Faction::UsForces | Faction::British => {
            m66::TerritoryRule::OwnBase
        }
    }
}

impl SimWorld {
    /// Why `rule` keeps `player_id` from building at `(x, z)`, or `None`.
    fn territory_block(
        &self,
        player_id: PlayerId,
        rule: m66::TerritoryRule,
        x: f32,
        z: f32,
    ) -> Option<TerritoryBlock> {
        use m66::TerritoryRule as R;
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
                let (x, z) = (hx + ang.cos() * radius, hz + ang.sin() * radius);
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
    pub fn field_defense_territory_block(
        &self,
        player_id: PlayerId,
        kind: FieldDefenseKind,
        x: f32,
        z: f32,
    ) -> Option<TerritoryBlock> {
        self.territory_block(player_id, m66::defense_territory_rule(kind), x, z)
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
            let (x, z) = (p.hq_x + a.cos() * r, p.hq_z + a.sin() * r);
            if w.base_building_placement_ok(player_id, kind, x, z) {
                return (x, z);
            }
        }
    }
    panic!("no {kind:?} site in player {player_id}'s base");
}

// ---- BUG-277: MG42, Medic Station and Command Post bunker upgrades ------------------------

/// Retail price of every bunker upgrade (`bunker_mg42_addition_mp`,
/// `bunker_medic_station_mp`, `bunker_command_mp`, `fighting_position_mg_addition_mp`).
pub const BUNKER_UPGRADE_COST_MUN: f32 = 60.0;
/// Retail seconds each of them takes.
pub const BUNKER_UPGRADE_SECS: f32 = 20.0;
/// `bunker_command_mp`: reinforce radius +25 m on a bunker that has none.
pub const COMMAND_BUNKER_REINFORCE_M: f32 = 25.0;
/// `bunker_mg42_addition_mp`: sight +5 m.
pub const BUNKER_MG_SIGHT_BONUS_M: f32 = 5.0;
/// `bunker_medic_station_mp`, `bunker_command_mp`, `fighting_position_mg_addition_mp`:
/// sight +25 m.
pub const BUNKER_SUPPORT_SIGHT_BONUS_M: f32 = 25.0;
/// Reach (m) of every bunker machine gun.
pub const BUNKER_MG_RANGE_M: f32 = 45.0;
/// Traverse either side of the bunker's front (`tracking/normal` -45..45 degrees).
pub const BUNKER_MG_HALF_ARC: f32 = std::f32::consts::FRAC_PI_4;

/// A bunker upgrade under way.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BunkerResearch {
    pub upgrade: BunkerUpgrade,
    pub remaining_secs: f32,
}

/// Milestone 69 sim state.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct M69State {
    /// Bunker upgrades under way, by field defense id.
    #[serde(default)]
    pub(crate) bunker_research: BTreeMap<u32, BunkerResearch>,
    /// Bursts left in each bunker machine gun's belt.
    #[serde(default)]
    pub(crate) bunker_belts: BTreeMap<u32, u32>,
    /// Players an sWS half-track has reached (retail `call_sws_upgrade`, BUG-278).
    #[serde(default)]
    pub(crate) sws_called: std::collections::BTreeSet<crate::PlayerId>,
}

/// What render shows on a bunker's upgrade card.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BunkerUpgradeStatus {
    /// The upgrade fitted or under way ([`BunkerUpgrade::None`] when neither).
    pub upgrade: BunkerUpgrade,
    /// 0..1 while under way, 1 once fitted.
    pub progress: f32,
    pub done: bool,
}

/// The upgrades a `Bunker`-kind structure offers, in retail card order. Only the Wehrmacht
/// bunker has three. A USF Fighting Position takes a .50 cal and an OKW bunker an MG42;
/// the Soviet nest and the concrete MG bunker come armed, and forward headquarters, field
/// camps, repair stations and gun pits take none. `ebp` is the retail blueprint when the
/// structure was raised from one.
pub fn bunker_upgrade_choices(ebp: Option<&str>, faction: Faction) -> &'static [BunkerUpgrade] {
    const ALL: &[BunkerUpgrade] = &[
        BunkerUpgrade::Mg,
        BunkerUpgrade::Medic,
        BunkerUpgrade::Command,
    ];
    const MG: &[BunkerUpgrade] = &[BunkerUpgrade::Mg];
    match ebp {
        Some("bunker_mp") => ALL,
        Some("fighting_position_mp" | "fighting_position_riflemen_mp" | "bunker_westgerman_mp") => {
            MG
        }
        Some(_) => &[],
        None => match faction {
            Faction::Wehrmacht => ALL,
            Faction::UsForces | Faction::Okw => MG,
            Faction::Soviet | Faction::British => &[],
        },
    }
}

/// Sight (m) of a finished field defense, its bunker upgrade included.
pub fn defense_vision_m(d: &FieldDefense) -> Option<f32> {
    let base = m35::field_defense_vision_m(d.kind)?;
    if d.kind != FieldDefenseKind::Bunker {
        return Some(base);
    }
    Some(
        base + match (d.bunker_upgrade, d.faction) {
            (BunkerUpgrade::None, _) => 0.0,
            (BunkerUpgrade::Mg, Faction::UsForces)
            | (BunkerUpgrade::Medic | BunkerUpgrade::Command, _) => BUNKER_SUPPORT_SIGHT_BONUS_M,
            (BunkerUpgrade::Mg, _) => BUNKER_MG_SIGHT_BONUS_M,
        },
    )
}

/// The machine gun inside a bunker of `faction`: `bunker_mg42_mp` (also the concrete
/// bunker's `pillbox_mg42_mp`), `m2hb_50cal_fighting_position_mp` or
/// `dshk38_bunker_emplacement_mp`. Suppression carries the x100 infantry row.
pub(crate) fn bunker_gun(faction: Faction) -> stats::WeaponStats {
    let mut w = stats::WeaponStats {
        range_near: 10.0,
        range_far: BUNKER_MG_RANGE_M,
        rounds_per_burst: 1,
        nearby_suppression_radius: 13.0,
        nearby_suppression_mult: 0.8,
        target_suppressed_acc_mult: 0.5,
        target_pinned_acc_mult: 0.25,
        target_suppressed_supp_mult: 0.5,
        target_pinned_supp_mult: 0.1,
        disable_moving_firing: true,
        ..Default::default()
    };
    if matches!(faction, Faction::UsForces | Faction::Soviet) {
        let us = faction == Faction::UsForces;
        w.name = if us { "M2HB .50 cal" } else { "DShK 38" }.to_string();
        w.damage = 16.0;
        (w.range_mid, w.range_far_band) = (25.0, 45.0);
        (w.acc_near, w.acc_mid, w.acc_far) = (0.6, 0.55, 0.4);
        (w.pen_near, w.pen_mid, w.pen_far) = if us { (3.0, 2.0, 1.0) } else { (2.0, 2.0, 2.0) };
        w.burst_duration_secs = 1.0;
        (
            w.burst_dur_mult_near,
            w.burst_dur_mult_mid,
            w.burst_dur_mult_far,
        ) = (1.375, 1.125, 1.0);
        w.burst_rate_of_fire = 6.0;
        (
            w.burst_rof_mult_near,
            w.burst_rof_mult_mid,
            w.burst_rof_mult_far,
        ) = (1.0, 0.8333, 0.6667);
        w.cooldown_secs = 1.575;
        (w.cd_mult_near, w.cd_mult_mid, w.cd_mult_far) = (0.75, 1.0, 1.75);
        (w.mag_size, w.reload_secs) = (12, 3.5);
        w.aim_time_secs = if us { 0.4375 } else { 0.125 };
        w.suppression_per_shot = 0.06;
    } else {
        w.name = "MG42".to_string();
        w.damage = 3.0;
        // Mid and far bands are unset: the engine puts them at their defaults.
        (w.range_mid, w.range_far_band) = (-1.0, -1.0);
        (w.acc_near, w.acc_mid, w.acc_far) = (0.5, 0.3125, 0.125);
        (w.pen_near, w.pen_mid, w.pen_far) = (2.2, 1.8, 1.4);
        w.burst_duration_secs = 1.975;
        (
            w.burst_dur_mult_near,
            w.burst_dur_mult_mid,
            w.burst_dur_mult_far,
        ) = (2.0, 1.5, 1.0);
        w.burst_rate_of_fire = 16.0;
        (
            w.burst_rof_mult_near,
            w.burst_rof_mult_mid,
            w.burst_rof_mult_far,
        ) = (1.2, 1.1, 1.0);
        w.cooldown_secs = 2.0;
        (w.cd_mult_near, w.cd_mult_mid, w.cd_mult_far) = (0.5, 0.75, 1.0);
        (w.mag_size, w.reload_secs) = (5, 6.0);
        (w.reload_mult_near, w.reload_mult_mid, w.reload_mult_far) = (0.5, 0.75, 1.0);
        w.aim_time_secs = 0.125;
        w.suppression_per_shot = 0.0125;
    }
    w.cover_table.heavy = stats::CoverMods::new(0.5, 0.5, 0.1);
    w.cover_table.light = stats::CoverMods::new(0.5, 1.0, 0.5);
    w.cover_table.garrison = stats::CoverMods::new(0.55, 0.5, 0.0);
    w.cover_table.negative = stats::CoverMods::new(1.25, 1.25, 1.5);
    w
}

impl SimWorld {
    /// The upgrades field defense `id` can still or could ever take ([`bunker_upgrade_choices`]);
    /// empty for anything but a bunker.
    pub fn bunker_upgrades_offered(&self, id: u32) -> &'static [BunkerUpgrade] {
        match self.field_defenses.iter().find(|d| d.id == id) {
            Some(d) if d.kind == FieldDefenseKind::Bunker => bunker_upgrade_choices(
                self.retail_placed.get(&id).map(|p| p.ebp.as_str()),
                d.faction,
            ),
            _ => &[],
        }
    }

    /// The upgrade fitted to, or under way in, bunker `id`.
    pub fn bunker_upgrade_status(&self, id: u32) -> BunkerUpgradeStatus {
        if let Some(r) = self.m69.bunker_research.get(&id) {
            let progress = (1.0 - r.remaining_secs / BUNKER_UPGRADE_SECS).clamp(0.0, 1.0);
            return BunkerUpgradeStatus {
                upgrade: r.upgrade,
                progress,
                done: false,
            };
        }
        let upgrade = self
            .field_defenses
            .iter()
            .find(|d| d.id == id)
            .map_or(BunkerUpgrade::None, |d| d.bunker_upgrade);
        let done = upgrade != BunkerUpgrade::None;
        BunkerUpgradeStatus {
            upgrade,
            progress: if done { 1.0 } else { 0.0 },
            done,
        }
    }

    /// Whether bunker `id` of `player_id` is free to start `upgrade` (its price aside): it
    /// offers it, stands finished in connected friendly ground and has no other upgrade
    /// fitted or under way. The three exclude each other.
    pub fn bunker_upgrade_available(
        &self,
        player_id: PlayerId,
        id: u32,
        upgrade: BunkerUpgrade,
    ) -> bool {
        self.bunker_upgrades_offered(id).contains(&upgrade)
            && !self.m69.bunker_research.contains_key(&id)
            && self.field_defenses.iter().any(|d| {
                d.id == id
                    && d.owner == player_id
                    && !d.destroyed
                    && d.hp > 0.0
                    && d.build_progress >= 0.999
                    && d.bunker_upgrade == BunkerUpgrade::None
                    && self
                        .territory_block(player_id, m66::TerritoryRule::FriendlySupplied, d.x, d.z)
                        .is_none()
            })
    }

    /// Pay for `upgrade` and start its 20 s of work. Returns whether it started.
    pub(crate) fn start_bunker_upgrade(
        &mut self,
        player_id: PlayerId,
        id: u32,
        upgrade: BunkerUpgrade,
    ) -> bool {
        if !self.bunker_upgrade_available(player_id, id, upgrade) {
            return false;
        }
        let Some((x, z)) = self
            .field_defenses
            .iter()
            .find(|d| d.id == id)
            .map(|d| (d.x, d.z))
        else {
            return false;
        };
        let purse = &mut self.players[player_id as usize].resources;
        if purse.munitions < BUNKER_UPGRADE_COST_MUN {
            self.note_resource_denied(player_id, 0.0, BUNKER_UPGRADE_COST_MUN, 0.0, 0);
            return false;
        }
        purse.munitions -= BUNKER_UPGRADE_COST_MUN;
        self.m69.bunker_research.insert(
            id,
            BunkerResearch {
                upgrade,
                remaining_secs: BUNKER_UPGRADE_SECS,
            },
        );
        self.push_ticker(x, z, "UPGRADING BUNKER", TickerKind::Xp);
        true
    }

    /// Per tick: work on bunker upgrades; a lost bunker loses its work.
    pub(crate) fn step_m69(&mut self) {
        if self.m69.bunker_research.is_empty() && self.m69.bunker_belts.is_empty() {
            return;
        }
        let standing: BTreeSet<u32> = self
            .field_defenses
            .iter()
            .filter(|d| !d.destroyed && d.hp > 0.0)
            .map(|d| d.id)
            .collect();
        self.m69
            .bunker_research
            .retain(|id, _| standing.contains(id));
        self.m69.bunker_belts.retain(|id, _| standing.contains(id));
        for r in self.m69.bunker_research.values_mut() {
            r.remaining_secs -= SIM_DT;
        }
        let done: Vec<(u32, BunkerUpgrade)> = self
            .m69
            .bunker_research
            .iter()
            .filter(|(_, r)| r.remaining_secs <= 0.0)
            .map(|(id, r)| (*id, r.upgrade))
            .collect();
        for (id, upgrade) in done {
            self.m69.bunker_research.remove(&id);
            let Some(d) = self.field_defenses.iter_mut().find(|d| d.id == id) else {
                continue;
            };
            d.bunker_upgrade = upgrade;
            d.fire_cd = 0.0;
            let (x, z) = (d.x, d.z);
            let label = match upgrade {
                BunkerUpgrade::Mg => "MG BUNKER READY!",
                BunkerUpgrade::Medic => "MEDIC STATION READY!",
                BunkerUpgrade::Command => "COMMAND POST READY!",
                BunkerUpgrade::None => continue,
            };
            self.push_ticker(x, z, label, TickerKind::Xp);
        }
    }

    /// Words of the M69 state for [`SimWorld::state_hash`].
    pub(crate) fn m69_hash_words(&self) -> Vec<u64> {
        let research = self.m69.bunker_research.iter().map(|(id, r)| {
            u64::from(*id)
                ^ ((r.upgrade as u64) << 56)
                ^ (u64::from(r.remaining_secs.to_bits()) << 20)
                ^ 0x6901
        });
        let belts = self
            .m69
            .bunker_belts
            .iter()
            .map(|(id, n)| (u64::from(*id) << 8) ^ (u64::from(*n) << 40) ^ 0x6902);
        let sws = self
            .m69
            .sws_called
            .iter()
            .map(|&p| u64::from(p) ^ 0x6903_0000);
        research.chain(belts).chain(sws).collect()
    }

    /// One burst of the machine gun in bunker `self.field_defenses[i]` at the nearest enemy
    /// it sees within 45 m and 45 degrees of its front. The gun rolls every round and works
    /// through its belt like a squad's machine gun. `None` when nothing is in the arc.
    pub(crate) fn fire_bunker_mg(&mut self, i: usize) -> Option<ShotEvent> {
        let d = &self.field_defenses[i];
        let (id, owner, team, faction, x, z, yaw) =
            (d.id, d.owner, d.team, d.faction, d.x, d.z, d.yaw);
        let gun = bunker_gun(faction);
        let in_arc = |sq: &Squad| {
            let off = (sq.x - x).atan2(sq.z - z) - yaw;
            let off = (off + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI;
            off.abs() <= BUNKER_MG_HALF_ARC
        };
        let (tid, d2) = self
            .squads
            .values()
            .filter(|s| {
                s.team != team && s.models > 0 && s.boarded_in.is_none() && !s.abandoned_vehicle
            })
            // Rounds chip scout cars and half-tracks; tanks are not worth the belt.
            .filter(|s| s.armor_front <= 40.0)
            .map(|s| (s, dist_sq(x, z, s.x, s.z)))
            .filter(|&(s, d2)| {
                d2 <= BUNKER_MG_RANGE_M * BUNKER_MG_RANGE_M
                    && in_arc(s)
                    && self.is_squad_visible_to_team(s.id, team)
                    && !self.line_blocked_by_smoke(x, z, s.x, s.z)
                    && !self.hedgerow_blocks_los(x, z, s.x, s.z)
                    && !self.shot_blocker_between(x, z, s.x, s.z)
            })
            .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.id.cmp(&b.0.id)))
            .map(|(s, d2)| (s.id, d2))?;
        let dist = d2.sqrt();
        let target = self.squads.get(&tid)?.clone();
        let rounds = gun.rounds_in_burst(dist, false);
        let mut per_round = gun.suppression_per_shot;
        if self.has_bulletin(owner, IntelBulletinId::MgSuppression) {
            per_round *= 1.08;
        }
        let supp: Vec<(SquadId, f32)> = self
            .squads
            .values()
            .filter(|s| {
                s.team != team && s.models > 0 && !s.role.is_vehicle() && s.boarded_in.is_none()
            })
            .filter_map(|s| {
                let near = if s.id == tid {
                    1.0
                } else if dist_sq(s.x, s.z, target.x, target.z)
                    <= gun.nearby_suppression_radius.powi(2)
                    && self.is_squad_visible_to_team(s.id, team)
                {
                    gun.nearby_suppression_mult
                } else {
                    return None;
                };
                let (cover, negative) = self.effective_cover_against(s, x, z);
                let m = gun
                    .received_cover_mods_on(s.garrisoned_in.is_some(), cover, negative)
                    .2;
                Some((
                    s.id,
                    m52_suppression::burst_suppression_on(s, &gun, per_round * near * m, rounds),
                ))
            })
            .collect();
        let tick = self.tick;
        for (sid, amount) in supp {
            if amount > 0.0
                && let Some(s) = self.squads.get_mut(&sid)
            {
                s.receive_suppression(amount, tick);
            }
        }
        let (cover, negative) = self.effective_cover_against(&target, x, z);
        let (cov_acc, cov_dmg, _) =
            gun.received_cover_mods_on(target.garrisoned_in.is_some(), cover, negative);
        let (recv_acc, recv_dmg) = received_fire_mods(&target, &gun);
        let acc = (gun.interp_accuracy(dist) * target.target_size * cov_acc * recv_acc).max(0.0);
        let vehicle = target.role.is_vehicle();
        let armor = if is_rear_armor_hit(x, z, target.x, target.z, target.facing_yaw) {
            target.armor_rear
        } else {
            target.armor_front
        };
        let pen = penetration_ratio(gun.interp_penetration(dist), armor);
        let source = DamageSource::labeled(
            owner,
            FieldDefenseKind::Bunker.display_name(faction),
            SquadRole::MachineGun,
            false,
        );
        let (mut hit, mut penetrated, mut wiped) = (false, false, false);
        for _ in 0..rounds {
            if self.next_rand_f32() > acc {
                continue;
            }
            hit = true;
            if vehicle && !shot_penetrates(self.next_rand_f32(), pen) {
                continue;
            }
            penetrated = true;
            wiped |= self.hurt_and_record(
                tid,
                gun.damage * cov_dmg * recv_dmg / target.m86.work_damage,
                &source,
            );
        }
        if wiped {
            self.cleanup_dead_squads(vec![tid]);
        }
        let mut belt = self.m69.bunker_belts.get(&id).copied().unwrap_or(0);
        self.field_defenses[i].fire_cd =
            m48::next_secondary_cycle(&gun, &mut belt, dist, false, 1.0, 1.0);
        self.m69.bunker_belts.insert(id, belt);
        Some(ShotEvent {
            from: (x, z),
            to: (target.x, target.z),
            team,
            is_cannon: false,
            hit,
            penetrated,
            is_sniper: false,
            sniper_kill: false,
            weapon_stem: crate::m36::WeaponStem::EMPTY,
        })
    }
}
