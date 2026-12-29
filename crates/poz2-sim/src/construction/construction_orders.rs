//! Starting, assisting and cancelling construction.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::*;
use crate::combat::attack_ground::squad_can_attack_ground;
use crate::commanders::super_heavy_cap::{commander_ability_super_heavy, is_super_heavy_sbps};

// ------------------------------------------------------------------ constants

/// Retail `construction_ext/max_engineers` (8): squads that can work one build site at once.
pub const MAX_BUILDERS_PER_SITE: usize = 8;

/// Retail normal AP shot of every AT gun (`zis3_76mm_m1942__at_gun_mp`, `75mm_pak_40_mp`,
/// `m1_57mm_at_gun__mp`, `brit_6_pounder_at_gun_mp`, `53k_45mm_m1937_at_gun_mp`, ...):
/// `area_effect/area_info/radius` 0.5 m.
pub const AT_GUN_AP_AOE_RADIUS_M: f32 = 0.5;

// ------------------------------------------------------------------ state

/// Milestone 26 bookkeeping kept beside the world.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct M26State {
    /// Cover-grid cells a finished defense stamped Heavy, with their previous value, so a
    /// cancelled, scuttled, crushed or destroyed defense gives the ground back.
    pub(crate) defense_cover: BTreeMap<u32, Vec<(usize, u8)>>,
    /// What each base building cost when placed `(manpower, munitions, fuel)`.
    pub(crate) building_paid: BTreeMap<BuildingId, (f32, f32, f32)>,
    /// KV-8: the weapon not in use (the flamethrower while the 45 mm gun is up, and back).
    pub(crate) kv8_stash: BTreeMap<SquadId, WeaponStats>,
    /// KV-8s that have the 45 mm gun up.
    pub kv8_gun_up: BTreeSet<SquadId>,
    /// Squads with Focused Sight on (SU-85).
    pub focused_sight: BTreeSet<SquadId>,
    /// Friendly-fire multiplier forced by the blast being resolved.
    pub(crate) ff_override: Option<f32>,
    /// Range bonus (m) from running abilities, by squad (Take Aim!).
    pub(crate) range_bonus: BTreeMap<SquadId, f32>,
}

/// Squads that build and repair base buildings: every army's engineers (Combat Engineers,
/// Pioneers, Rear Echelon, Sturmpioneers, Royal Engineers).
///
/// This is who works on a building site or a damaged building, for every army. Who has
/// production buildings to place is [`SimWorld::squad_can_build_base_structures`].
pub fn squad_can_build_building(sq: &Squad) -> bool {
    if sq.models == 0 || sq.role.is_vehicle() {
        return false;
    }
    sq.role == SquadRole::Pioneer
        || sq
            .retail_squad
            .eq_ignore_ascii_case(construction::retail_constructions::retail_builder_sbps(sq.origin_faction))
}

/// Squads that can build (or help build) a `kind` field defense: engineers build all of
/// them; line infantry (Conscripts, Grenadiers, Volksgrenadiers, Riflemen, Tommies,
/// Panzerfusiliers) the sandbags, trenches and the faction-legal items their menu has.
///
/// This is who can lend a hand on a site, whatever the commander. What a squad's own menu
/// lists is [`SimWorld::squad_buildable_defenses`].
pub fn squad_can_build_defense(sq: &Squad, kind: FieldDefenseKind) -> bool {
    if sq.models == 0 || sq.role.is_vehicle() {
        return false;
    }
    if squad_can_build_building(sq) {
        return true;
    }
    if FieldDefenseKind::can_build(sq.origin_faction, sq.role, None, kind) {
        return true;
    }
    if sq.role == SquadRole::LineInfantry
        && matches!(
            kind,
            FieldDefenseKind::Sandbags | FieldDefenseKind::SlitTrench
        )
    {
        return true;
    }
    // BUG-276 (M69): whatever the squad's own retail menu lists (the Grenadiers' bunker).
    construction::retail_constructions::offline_retail_constructions()
        .iter()
        .any(|r| {
            r.builder_sbps == sq.retail_squad
                && construction::retail_constructions::construction_runtime(&r.spec.ebp).field_kind() == Some(kind)
        })
}

/// Every field defense kind a squad's menu can list.
const FIELD_DEFENSE_KINDS: [FieldDefenseKind; 14] = [
    FieldDefenseKind::Sandbags,
    FieldDefenseKind::BarbedWire,
    FieldDefenseKind::LandMine,
    FieldDefenseKind::TankTrap,
    FieldDefenseKind::Bunker,
    FieldDefenseKind::MortarPit,
    FieldDefenseKind::Pak43,
    FieldDefenseKind::SlitTrench,
    FieldDefenseKind::Bofors,
    FieldDefenseKind::SeventeenPounder,
    FieldDefenseKind::TellerMine,
    FieldDefenseKind::SMineField,
    FieldDefenseKind::FuelCache,
    FieldDefenseKind::MunitionsCache,
];

/// Line infantry whose retail menu holds only a camp fire, which this build does not simulate.
/// The construction table has no row for them, so they are named here
/// (`live_squads_without_rows_have_nothing_we_simulate` checks them against their files).
pub(crate) const MENUS_WITH_NOTHING_SIMULATED: [&str; 2] =
    ["panzerfusilier_squad_mp", "tommy_squad_raid_mp"];

/// The base buildings an army's engineers can put up by hand, in tier order.
const TIER_BUILDINGS: [BuildingKind; 4] = [
    BuildingKind::Barracks,
    BuildingKind::SupportDepot,
    BuildingKind::MotorPool,
    BuildingKind::TankDepot,
];

// ------------------------------------------------------------------ world

impl SimWorld {
    // ---------------------------------------------------------------- build menus

    /// Whether `squad_id` may lay `kind` with what its owner's commander has unlocked so far:
    /// the gate of [`SimCommand::BuildFieldDefense`] before research, price and place.
    pub(crate) fn squad_lists_defense(&self, squad_id: SquadId, kind: FieldDefenseKind) -> bool {
        let Some(sq) = self.squads.get(&squad_id) else {
            return false;
        };
        let Some(player) = self.players.get(sq.owner as usize) else {
            return false;
        };
        // A bunker or emplacement on the squad's own retail menu is that construction.
        if let Some((_, unlocked)) = self.squad_emplacement_row(squad_id, kind) {
            return unlocked;
        }
        // Retail `aef_sandbags` and `aef_mine_riflemen_mp` require the Riflemen Field
        // Defenses commander passive: stock Riflemen build nothing at all.
        if player.faction == Faction::UsForces
            && sq.role == SquadRole::LineInfantry
            && matches!(kind, FieldDefenseKind::Sandbags | FieldDefenseKind::LandMine)
            && !self.riflemen_field_defenses(sq.owner)
        {
            return false;
        }
        // Milestone 53 (BUG-091): a bought commander upgrade opens exactly the retail rows
        // of this builder's menu it unlocks (Soviet Advanced Fortifications: tank traps;
        // Wehrmacht Defensive Fortifications: tank traps, slit trench), not a keyword
        // match's bunker, tank traps and sandbags for every fortification-like upgrade.
        // M69 (BUG-276): infantry menus count as the engineers' do.
        let by_role = FieldDefenseKind::can_build(player.faction, sq.role, player.commander, kind)
            || self.commander_field_defense(sq.owner, squad_id, kind);
        by_role && self.retail_menu_allows(sq, kind) || self.m53_retail_row_unlocks(squad_id, kind)
    }

    /// Whether the squad's own retail menu has a `kind` at all, open or still locked. A role
    /// stands for a whole army's line infantry or engineers, and some of its squads build less:
    /// partisans and airborne guards have no sandbags, storm troopers neither those nor wire.
    /// A squad without rows in the table goes by its role.
    fn retail_menu_allows(&self, sq: &Squad, kind: FieldDefenseKind) -> bool {
        // The caches are not in the table for every army, and the British ones moved to the
        // Infantry Sections on purpose (BUG-232).
        if kind.is_resource_cache() {
            return true;
        }
        if MENUS_WITH_NOTHING_SIMULATED.contains(&sq.retail_squad.as_str()) {
            return false;
        }
        let mut own = self
            .stats
            .retail_constructions
            .iter()
            .filter(|r| r.builder_sbps == sq.retail_squad)
            .peekable();
        own.peek().is_none()
            || own.any(|r| construction_runtime(&r.spec.ebp) == ConstructionRuntime::Field(kind))
    }

    /// The field defenses `squad_id`'s menu lists now. Those that still wait on research (the
    /// British Bofors and 17-pounder) are in it, those that need a commander's ability only
    /// once it is unlocked: US Forces Riflemen list none before Riflemen Field Defenses.
    pub fn squad_buildable_defenses(&self, squad_id: SquadId) -> Vec<FieldDefenseKind> {
        if !self.squads.get(&squad_id).is_some_and(|s| s.models > 0) {
            return Vec::new();
        }
        FIELD_DEFENSE_KINDS
            .into_iter()
            .filter(|&kind| self.squad_lists_defense(squad_id, kind))
            .collect()
    }

    /// Whether `squad_id` has any field defense or retail construction to build now. Show the
    /// Field Defenses button only for a squad that has.
    pub fn squad_can_build_defenses(&self, squad_id: SquadId) -> bool {
        self.squads.get(&squad_id).is_some_and(|s| s.models > 0)
            && (FIELD_DEFENSE_KINDS
                .into_iter()
                .any(|kind| self.squad_lists_defense(squad_id, kind))
                || self
                    .squad_retail_constructions(squad_id)
                    .iter()
                    .any(|v| v.unlocked && v.simulated))
    }

    /// The production buildings `squad_id` can put up by hand, in tier order, those still
    /// locked behind a battle phase or an earlier tier included. Only Soviet Combat Engineers
    /// and Wehrmacht Pioneers have any: the US Forces and the British order their command
    /// posts at the headquarters, the Oberkommando West sets up supply trucks.
    pub fn squad_buildable_base_structures(&self, squad_id: SquadId) -> Vec<BuildingKind> {
        let Some(sq) = self.squads.get(&squad_id).filter(|s| squad_can_build_building(s)) else {
            return Vec::new();
        };
        let Some(faction) = self.players.get(sq.owner as usize).map(|p| p.faction) else {
            return Vec::new();
        };
        if !engineers_build_base_structures(faction) {
            return Vec::new();
        }
        TIER_BUILDINGS
            .into_iter()
            .filter(|&kind| faction_builds(faction, kind))
            .collect()
    }

    /// Whether `squad_id` has production buildings to put up. Show the Production Buildings
    /// button only for a squad that has; Rear Echelon Troops never do.
    pub fn squad_can_build_base_structures(&self, squad_id: SquadId) -> bool {
        !self.squad_buildable_base_structures(squad_id).is_empty()
    }

    // ---------------------------------------------------------------- commands

    /// Milestone 26 command gate: Attack Ground needs a weapon that can, super-heavy call-ins
    /// and production stop at one per player. `None` drops the command.
    pub(crate) fn m26_gate_command(
        &mut self,
        player_id: PlayerId,
        cmd: &SimCommand,
    ) -> Option<SimCommand> {
        match cmd {
            SimCommand::Queued(inner) => {
                return self
                    .m26_gate_command(player_id, inner)
                    .map(|c| SimCommand::Queued(Box::new(c)));
            }
            SimCommand::AttackGround { squad_id, x, z } => {
                let sq = self.squads.get(squad_id)?;
                if sq.owner == player_id && !squad_can_attack_ground(sq) {
                    self.push_ticker(*x, *z, "CANNOT ATTACK GROUND", TickerKind::Bounce);
                    return None;
                }
            }
            // BUG-278 (M69): a retail commander's base-building unit is trained, never called in
            // through the legacy ability of the same slot.
            SimCommand::UseCommanderAbility { ability, .. }
                if self.legacy_ability_unlocks_base_unit(player_id, *ability) =>
            {
                return None;
            }
            SimCommand::UseCommanderAbility { ability, x, z }
                if commander_ability_super_heavy(*ability) =>
            {
                if self.player_at_super_heavy_cap(player_id) {
                    self.push_ticker(*x, *z, "ONLY ONE SUPER-HEAVY TANK!", TickerKind::Bounce);
                    return None;
                }
            }
            SimCommand::UseRetailCommanderAbility { slot, x, z } => {
                if self.retail_slot_calls_super_heavy(player_id, *slot)
                    && self.player_at_super_heavy_cap(player_id)
                {
                    self.push_ticker(*x, *z, "ONLY ONE SUPER-HEAVY TANK!", TickerKind::Bounce);
                    return None;
                }
            }
            SimCommand::ProduceRetail { sbps }
                if is_super_heavy_sbps(sbps) && self.player_at_super_heavy_cap(player_id) =>
            {
                let (x, z) = self
                    .players
                    .get(player_id as usize)
                    .map(|p| (p.hq_x, p.hq_z))
                    .unwrap_or_default();
                self.push_ticker(x, z, "ONLY ONE SUPER-HEAVY TANK!", TickerKind::Bounce);
                return None;
            }
            _ => {}
        }
        Some(cmd.clone())
    }

    /// The Milestone 26 commands.
    pub(crate) fn m26_apply_command(&mut self, player_id: PlayerId, cmd: &SimCommand) {
        match *cmd {
            SimCommand::CancelBuilding { building_id } => {
                self.cancel_building(player_id, building_id);
            }
            SimCommand::ConstructDefense {
                squad_id,
                defense_id,
            } => {
                self.order_construct_defense(player_id, squad_id, defense_id);
            }
            SimCommand::AttackAbandonedWeapon {
                squad_id,
                weapon_id,
            } => {
                self.order_attack_abandoned_weapon(player_id, squad_id, weapon_id);
            }
            SimCommand::CallInEmergencyEngineers => {
                self.call_in_emergency_engineers(player_id);
            }
            _ => {}
        }
    }

    /// Point `(x, z)` pulled 2 m inside the battlefield ([`Self::playable_bounds`]).
    pub fn clamp_to_playable(&self, x: f32, z: f32) -> (f32, f32) {
        self.playable_bounds().inset(match_play::order_rules::COMMAND_CLAMP_INSET_M).clamp(x, z)
    }

    // ---------------------------------------------------------------- 1. cancel

    /// Note what a base building cost when it was placed (for a full cancel refund).
    pub(crate) fn note_building_paid(&mut self, building_id: BuildingId, paid: (f32, f32, f32)) {
        self.m26.building_paid.insert(building_id, paid);
    }

    /// Whether `player_id` may cancel `building_id` now: their own base building, still
    /// under construction and standing (not an HQ ruin, not an sWS truck setting up).
    pub fn can_cancel_building(&self, player_id: PlayerId, building_id: BuildingId) -> bool {
        self.buildings.iter().any(|b| {
            b.id == building_id
                && b.owner == player_id
                && b.kind != BuildingKind::Hq
                && !b.is_complete()
                && b.hp > 0.0
                && !self.m22.wrecked.contains(&b.id)
                && !self.sws_setups.contains(&b.id)
        })
    }

    /// [`SimCommand::CancelBuilding`]: refund the full price, remove the site, free its
    /// footprint and stop its builders.
    pub fn cancel_building(&mut self, player_id: PlayerId, building_id: BuildingId) {
        if !self.can_cancel_building(player_id, building_id) {
            return;
        }
        let Some(idx) = self.buildings.iter().position(|b| b.id == building_id) else {
            return;
        };
        let b = self.buildings.remove(idx);
        let faction = self
            .players
            .get(player_id as usize)
            .map(|p| p.faction)
            .unwrap_or(Faction::Soviet);
        let (mp, mun, fuel) = self
            .m26
            .building_paid
            .remove(&building_id)
            .unwrap_or_else(|| {
                let (mp, fuel) = building_cost_for_faction(faction, b.kind);
                (mp, 0.0, fuel)
            });
        if let Some(p) = self.players.get_mut(player_id as usize) {
            p.resources.manpower += mp;
            p.resources.munitions += mun;
            p.resources.fuel += fuel;
        }
        self.nav
            .set_obstacle_disc(b.x, b.z, building_obstacle_radius(b.kind), false);
        for sq in self.squads.values_mut() {
            if sq.order == OrderKind::ConstructBuilding(building_id) {
                sq.order = OrderKind::None;
                sq.waypoints.clear();
                sq.target_pos = None;
                sq.cur_speed = 0.0;
            }
        }
        self.push_ticker(b.x, b.z, refund_label(mp, mun, fuel), TickerKind::Bounce);
    }

    /// Cancel (or scuttle) an owned field defense. Unfinished: the full price comes back
    /// (a retail construction its exact retail terms). Finished sandbags or wire: scuttled
    /// for nothing. Either way the placement goes and its cover with it.
    pub(crate) fn m26_cancel_field_defense(&mut self, player_id: PlayerId, defense_id: u32) {
        let Some(d) = self
            .field_defenses
            .iter()
            .find(|d| d.id == defense_id && d.owner == player_id && !d.destroyed)
        else {
            return;
        };
        let finished = d.build_progress >= 0.999;
        let (kind, x, z) = (d.kind, d.x, d.z);
        if finished
            && !matches!(
                kind,
                FieldDefenseKind::Sandbags | FieldDefenseKind::BarbedWire
            )
        {
            return;
        }
        let refund = if finished {
            (0.0, 0.0, 0.0)
        } else if let Some(p) = self.retail_placed.get(&defense_id) {
            p.paid
        } else {
            self.field_defense_terms(player_id, kind).0
        };
        if let Some(d) = self.field_defenses.iter_mut().find(|d| d.id == defense_id) {
            d.destroyed = true;
            d.hp = 0.0;
        }
        self.retail_placed.remove(&defense_id);
        self.restore_defense_cover(defense_id);
        let (mp, mun, fuel) = refund;
        if let Some(p) = self.players.get_mut(player_id as usize) {
            p.resources.manpower += mp;
            p.resources.munitions += mun;
            p.resources.fuel += fuel;
        }
        for sq in self.squads.values_mut() {
            if sq.owner == player_id && sq.order == OrderKind::ConstructDefense(defense_id) {
                sq.order = OrderKind::None;
                sq.waypoints.clear();
                sq.target_pos = None;
                sq.cur_speed = 0.0;
            }
        }
        let label = if finished {
            "SCUTTLED".to_string()
        } else {
            refund_label(mp, mun, fuel)
        };
        self.push_ticker(x, z, label, TickerKind::Bounce);
    }

    /// Record the cover cells a finished defense stamped Heavy (`cells` with old values).
    pub(crate) fn note_defense_cover(&mut self, defense_id: u32, cells: Vec<(usize, u8)>) {
        if !cells.is_empty() {
            self.m26
                .defense_cover
                .entry(defense_id)
                .or_default()
                .extend(cells);
        }
    }

    /// Give back the ground a defense's cover stamp took.
    pub(crate) fn restore_defense_cover(&mut self, defense_id: u32) {
        let Some(cells) = self.m26.defense_cover.remove(&defense_id) else {
            return;
        };
        // Another standing defense may share a cell: leave those Heavy.
        let shared: BTreeSet<usize> = self
            .m26
            .defense_cover
            .values()
            .flatten()
            .map(|(i, _)| *i)
            .collect();
        let map = self.map_mut();
        for (idx, old) in cells.into_iter().rev() {
            if !shared.contains(&idx) && idx < map.cover.cells.len() {
                map.cover.cells[idx] = old;
            }
        }
    }

    /// Defenses that are gone (destroyed, crushed, removed) give their cover back.
    fn restore_dead_defense_cover(&mut self) {
        if self.m26.defense_cover.is_empty() {
            return;
        }
        let gone: Vec<u32> = self
            .m26
            .defense_cover
            .keys()
            .copied()
            .filter(|id| {
                !self
                    .field_defenses
                    .iter()
                    .any(|d| d.id == *id && !d.destroyed)
            })
            .collect();
        for id in gone {
            self.restore_defense_cover(id);
        }
    }

    // ---------------------------------------------------------------- 2. assist

    /// [`SimCommand::ConstructDefense`]: send a squad to build, help build or repair one of
    /// its side's field defenses.
    pub fn order_construct_defense(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        defense_id: u32,
    ) {
        let Some(sq) = self.squads.get(&squad_id) else {
            return;
        };
        if sq.owner != player_id || sq.models == 0 || sq.retreating {
            return;
        }
        let team = sq.team;
        let Some(d) = self
            .field_defenses
            .iter()
            .find(|d| d.id == defense_id && !d.destroyed)
        else {
            return;
        };
        if d.team != team {
            return;
        }
        let unfinished = d.build_progress < 0.999;
        let damaged = !unfinished && d.hp < d.max_hp - 0.5;
        if !unfinished && !damaged {
            return;
        }
        let allowed = if unfinished {
            squad_can_build_defense(sq, d.kind)
        } else {
            // Repairs are engineers' work.
            squad_can_build_building(sq)
        };
        if !allowed {
            return;
        }
        self.release_garrison_for_order(player_id, squad_id);
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.order = OrderKind::ConstructDefense(defense_id);
            sq.capturing_point = None;
            sq.desired_facing = None;
        }
        self.approach_marker_site(squad_id, crate::construction::construction_markers::WorkSite::Defense(defense_id));
    }

    /// The first [`MAX_BUILDERS_PER_SITE`] squads (by id) working each site may add work.
    pub(crate) fn builder_allowed(order_counts: &mut BTreeMap<u32, usize>, site: u32) -> bool {
        let n = order_counts.entry(site).or_insert(0);
        *n += 1;
        *n <= MAX_BUILDERS_PER_SITE
    }

    // ---------------------------------------------------------------- 10. emergency engineers

    /// Whether `player_id` may call in emergency engineers: their HQ is a ruin and no
    /// engineer squad of theirs lives (nor walks on, nor trains).
    pub fn can_call_emergency_engineers(&self, player_id: PlayerId) -> bool {
        let hq_ruined = self.buildings.iter().any(|b| {
            b.owner == player_id && b.kind == BuildingKind::Hq && (b.hp <= 0.0 || !b.is_complete())
        });
        if !hq_ruined {
            return false;
        }
        let has_engineers = self
            .squads
            .values()
            .any(|s| s.owner == player_id && s.models > 0 && squad_can_build_building(s));
        let training = self.buildings.iter().any(|b| {
            b.owner == player_id
                && b.production_queue
                    .iter()
                    .any(|p| p.role == SquadRole::Pioneer)
        });
        !has_engineers && !training
    }

    /// Manpower the emergency engineers cost: the faction's normal engineer price.
    pub fn emergency_engineers_cost(&self, player_id: PlayerId) -> f32 {
        let Some(p) = self.players.get(player_id as usize) else {
            return 0.0;
        };
        self.stats
            .get_for_faction(p.faction, SquadRole::Pioneer)
            .cost_mp
    }

    /// [`SimCommand::CallInEmergencyEngineers`]: one engineer squad walks on from the map
    /// edge and heads for the HQ ruin to rebuild it.
    pub fn call_in_emergency_engineers(&mut self, player_id: PlayerId) -> Option<SquadId> {
        if !self.can_call_emergency_engineers(player_id) {
            return None;
        }
        let faction = self.players.get(player_id as usize)?.faction;
        let cost = self.emergency_engineers_cost(player_id);
        if self.players[player_id as usize].resources.manpower < cost {
            let (x, z) = (
                self.players[player_id as usize].hq_x,
                self.players[player_id as usize].hq_z,
            );
            self.push_ticker(x, z, "NOT ENOUGH MANPOWER", TickerKind::Bounce);
            return None;
        }
        self.players[player_id as usize].resources.manpower -= cost;
        let bp = self
            .stats
            .get_for_faction(faction, SquadRole::Pioneer)
            .clone();
        let hq = self
            .buildings
            .iter()
            .find(|b| b.owner == player_id && b.kind == BuildingKind::Hq)
            .map(|b| (b.id, b.x, b.z));
        let dest = hq
            .map(|(_, x, z)| (x, z))
            .unwrap_or_else(|| self.default_call_in_rally(player_id, false));
        let sid = self.deploy_call_in(player_id, bp, "EMERGENCY ENGINEERS ARRIVING", dest)?;
        if let Some((hq_id, _, _)) = hq {
            // Rebuilding starts once the squad is on the map; the order rides the queue.
            if let Some(sq) = self.squads.get_mut(&sid) {
                sq.order_queue.push_back(SimCommand::ConstructBuilding {
                    squad_id: sid,
                    building_id: hq_id,
                });
            }
        }
        Some(sid)
    }

    // ---------------------------------------------------------------- per tick

    /// Milestone 26 per-tick work before movement: Focused Sight upkeep, emergency
    /// engineer AI.
    pub(crate) fn step_m26_before_movement(&mut self) {
        self.arm_new_kv8s();
        self.m26
            .focused_sight
            .retain(|id| self.squads.get(id).is_some_and(|s| s.models > 0));
        self.m26
            .kv8_gun_up
            .retain(|id| self.squads.contains_key(id));
        self.m26
            .kv8_stash
            .retain(|id, _| self.squads.contains_key(id));
        self.m26
            .range_bonus
            .retain(|id, _| self.squads.contains_key(id));
    }

    /// Milestone 26 per-tick work after movement: crushing sandbags and wire, settling team
    /// weapons, cover of dead defenses.
    pub(crate) fn step_m26_after_movement(&mut self) {
        self.crush_built_defenses();
        self.settle_team_weapons();
        self.restore_dead_defense_cover();
    }
}

fn refund_label(mp: f32, mun: f32, fuel: f32) -> String {
    let mut parts = Vec::new();
    if mp > 0.0 {
        parts.push(format!("+{mp:.0} MP"));
    }
    if mun > 0.0 {
        parts.push(format!("+{mun:.0} MUN"));
    }
    if fuel > 0.0 {
        parts.push(format!("+{fuel:.0} F"));
    }
    if parts.is_empty() {
        "CONSTRUCTION CANCELLED".to_string()
    } else {
        format!("CANCELLED {}", parts.join(" "))
    }
}

/// Group per-round damage into one packet per firing soldier: rounds `i` belong to
/// shooter `i / rounds_per_burst`, so one soldier's burst lands on one enemy soldier and
/// damage past that soldier's health is lost.
pub(crate) fn group_hits_per_shooter(hits: &[(u32, f32)], rounds_per_burst: u32) -> Vec<f32> {
    let per = rounds_per_burst.max(1);
    let mut out: BTreeMap<u32, f32> = BTreeMap::new();
    for &(shot, d) in hits {
        *out.entry(shot / per).or_insert(0.0) += d;
    }
    out.into_values().filter(|d| *d > 0.0).collect()
}
