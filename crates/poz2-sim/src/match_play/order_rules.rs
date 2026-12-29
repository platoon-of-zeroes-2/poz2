//! Rules every player order passes: map bounds, reinforce cancel, hold fire.
//!
//! - Reinforce cancel with a full refund, an explicit vault over light cover, the Conscript
//!   tripwire flare and the PaK 40's Target Weak Point.
//! - Player orders are clamped inside the playable rect.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use std::collections::{BTreeMap, BTreeSet};

use crate::{PlayerId, SIM_DT, SimWorld, Squad, SquadId, TickerKind};
use crate::cover::cover_vaulting::Vault;
use crate::movement::battlefield_arrivals::WalkOn;
use crate::protocol::{
    BuildingKind, CommanderSquadUpgrade, Faction, FieldDefenseKind, SimCommand, SquadUpgrade,
};
use crate::squads::soviet_army_rules::{lays_wide_sandbags, seven_man_blocked};

/// Extra sight of a garrisoned squad (m). Retail authors no `hold_ext` sight field; JD's
/// brief asks for 10-12 m and the renderer's fog already adds 12 m from the building.
pub const GARRISON_SIGHT_BONUS_M: f32 = 12.0;
/// Player orders land at least this far inside the playable edge (m).
pub const COMMAND_CLAMP_INSET_M: f32 = 2.0;
/// How far from the first click the second one of an aircraft's bearing is put (m).
const BEARING_ARM_M: f32 = 20.0;

/// Lane A's private per-match state.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct M21State {
    /// Manpower paid for each queued reinforcement, oldest first.
    reinforce_paid: BTreeMap<SquadId, Vec<f32>>,
    pub(crate) vaults: BTreeMap<SquadId, Vault>,
    /// Where the middle of each squad stood that a vault has carried on in this tick.
    #[serde(skip)]
    pub(crate) carried: BTreeMap<SquadId, (f32, f32)>,
    pub(crate) walk_ons: BTreeMap<SquadId, WalkOn>,
    /// Sandbag walls Conscripts built.
    pub(crate) wide_sandbags: BTreeSet<u32>,
    pub(crate) flare_recharge: BTreeMap<SquadId, f32>,
    pub(crate) pending_flares: BTreeMap<SquadId, (f32, f32)>,
    pub(crate) weak_point_recharge: BTreeMap<SquadId, f32>,
    /// PaK 40s aiming a Target Weak Point shell: `(target, seconds left)`.
    pub(crate) weak_point_aim: BTreeMap<SquadId, (SquadId, f32)>,
    pub(crate) next_flare_id: u32,
    /// Set while a Molotov's flame splash runs through the blast code (no explosion).
    pub(crate) flame_splash: bool,
}

impl M21State {
    /// The squads a vault has carried on in this tick, and where the middle of each stood
    /// before that.
    pub(crate) fn carried(&self) -> &BTreeMap<SquadId, (f32, f32)> {
        &self.carried
    }
}

impl SimWorld {
    /// Sight radius a squad sees with: garrisoned squads add [`GARRISON_SIGHT_BONUS_M`].
    pub fn effective_sight_radius(&self, sq: &Squad) -> f32 {
        // SU-85 Focused Sight: all-round sight shrinks to the retail cone start radius; the
        // cone itself is [`SimWorld::squad_focused_sight_cone`] (Milestone 26).
        if self.m26.focused_sight.contains(&sq.id) {
            return crate::combat::aim_and_sight_buffs::FOCUSED_SIGHT_INNER_RADIUS_M.min(sq.effective_vision_radius());
        }
        if sq.garrisoned_in.is_some() {
            sq.vision_radius + sq.m86.sight_add + GARRISON_SIGHT_BONUS_M
        } else {
            // Optics Damaged (Milestone 33) cuts a vehicle's sight to 12 m until repaired.
            sq.effective_vision_radius()
        }
    }

    /// Manpower one queued reinforcement costs `squad_id` and the seconds it takes.
    pub(crate) fn reinforce_cost_and_time(
        &self,
        faction: Faction,
        squad_id: SquadId,
    ) -> (f32, f32) {
        self.squads
            .get(&squad_id)
            .map(|s| {
                // Milestone 36: the squad's own retail blueprint (body ebps
                // `cost_ext.time_cost` scaled by sbps `squad_reinforce_ext.time_cost_percentage`),
                // not the generic blueprint of its role.
                // M75 (BUG-408): a captured gun reinforces at its capturer crew's price.
                let stem = s.crew_stem();
                if self.stats.live_squads.contains(stem)
                    && let Some(bp) = self.stats.retail_unit_blueprint(stem)
                    && bp.reinforce_cost_mp > 0.0
                    && bp.reinforce_time_per_model_secs > 0.0
                {
                    // Milestone 63 (BUG-214): retail `squad_cost_manpower_modifier` of a
                    // rank cuts the price of each soldier (Royal Engineers Vet 3: 26 -> 23).
                    let vet = if s.vet_level > 0 || s.upgrade_mods.is_some() {
                        s.vet_mods().squad_cost_mp_mult
                    } else {
                        1.0
                    };
                    return (bp.reinforce_cost_mp * vet, bp.reinforce_time_per_model_secs);
                }
                let bp = self
                    .stats
                    .get_for_faction(s.crew_faction.unwrap_or(faction), s.role);
                let cost = if bp.reinforce_cost_mp > 0.1 {
                    bp.reinforce_cost_mp
                } else if bp.models <= 1 {
                    30.0
                } else {
                    (0.5 * bp.cost_mp / bp.models as f32).clamp(18.0, 42.0)
                };
                (cost, bp.reinforce_time_per_model_secs.max(4.0))
            })
            .unwrap_or((25.0, 5.0))
    }

    pub(crate) fn note_reinforce_paid(&mut self, squad_id: SquadId, cost: f32) {
        self.m21
            .reinforce_paid
            .entry(squad_id)
            .or_default()
            .push(cost);
    }

    // ---------------------------------------------------------------- command gate

    /// Player orders pass through here: walk-on squads refuse them, coordinates are clamped
    /// inside the playable rect, and the HQ / 7-man rules turn orders away. `None` drops it.
    #[allow(
        clippy::only_used_in_recursion,
        reason = "the gate itself is player-agnostic; the issuing player stays in its signature for the caller and tests"
    )]
    pub(crate) fn m21_sanitize_command(
        &self,
        player_id: PlayerId,
        cmd: &SimCommand,
    ) -> Option<SimCommand> {
        if let SimCommand::Queued(inner) = cmd {
            return self
                .m21_sanitize_command(player_id, inner)
                .map(|c| SimCommand::Queued(Box::new(c)));
        }
        if let Some(id) = cmd.squad_id()
            && let Some(sq) = self.squads.get(&id)
            && self.is_entering_battlefield(sq)
        {
            return None;
        }
        let bounds = self.playable_bounds().inset(COMMAND_CLAMP_INSET_M);
        let cl = |x: &mut f32, z: &mut f32| (*x, *z) = bounds.clamp(*x, *z);
        let mut out = cmd.clone();
        // Milestone 60 (BUG-166): a target that is not a number is no order at all.
        if !crate::match_play::order_rules::command_points_finite(&out) {
            return None;
        }
        match &mut out {
            SimCommand::BuildStructure { kind: BuildingKind::Hq, .. } => return None,
            SimCommand::UpgradeSquad { squad_id, upgrade: SquadUpgrade::SevenMan } => {
                if self.squads.get(squad_id).is_some_and(seven_man_blocked) {
                    return None;
                }
            }
            SimCommand::UpgradeSquadCommander { squad_id, upgrade, .. }
                if matches!(
                    upgrade,
                    CommanderSquadUpgrade::ConscriptPpsh | CommanderSquadUpgrade::ConscriptPtrs
                ) && self.squads.get(squad_id).is_some_and(|s| s.has_seven_man) =>
            {
                return None;
            }
            SimCommand::Move { x, z, .. }
            | SimCommand::AttackMove { x, z, .. }
            | SimCommand::ReverseMove { x, z, .. }
            | SimCommand::BuildStructure { x, z, .. }
            | SimCommand::SendSwsTruck { x, z, .. }
            | SimCommand::BuildFieldDefense { x, z, .. }
            | SimCommand::SetRallyPoint { x, z, .. }
            | SimCommand::SetBuildingRally { x, z, .. }
            | SimCommand::SetBuildingRallyPoint { x, z, .. }
            | SimCommand::PlaceRadioBeacon { x, z, .. }
            | SimCommand::VaultCover { x, z, .. }
            | SimCommand::PlantTripwireFlare { x, z, .. }
            // Milestone 60 (BUG-166): every other order with a ground target stays on the
            // map too (fire, throws, barrages, abilities, call-ins, constructions, pings).
            | SimCommand::BuildRetailConstruction { x, z, .. }
            | SimCommand::AttackGround { x, z, .. }
            | SimCommand::ThrowSmoke { x, z, .. }
            | SimCommand::ThrowGrenade { x, z, .. }
            | SimCommand::ThrowAtGrenade { x, z, .. }
            | SimCommand::UseCommanderAbility { x, z, .. }
            | SimCommand::UseRetailCommanderAbility { x, z, .. }
            | SimCommand::Barrage { x, z, .. }
            | SimCommand::FireBaseArtillery { x, z, .. }
            | SimCommand::CallOffMapDirectional { x, z, .. }
            | SimCommand::VaultBarrier { x, z, .. } => cl(x, z),
            SimCommand::CreepingBarrage { start_x, start_z, end_x, end_z, .. }
            | SimCommand::UseDirectionalCommanderAbility { start_x, start_z, end_x, end_z, .. } => {
                cl(start_x, start_z);
                cl(end_x, end_z);
            }
            SimCommand::ActivateSquadAbility {
                target_x, target_z, end_x, end_z, ability_stem, ..
            } => {
                let flown = crate::commanders::recon_flights::is_directional_recon(ability_stem)
                    || crate::commanders::directional_air_strikes::directional_air_strike(ability_stem).is_some();
                let tail = (*target_x, *target_z);
                cl(target_x, target_z);
                if let (Some(ex), Some(ez)) = (end_x.as_mut(), end_z.as_mut()) {
                    match crate::commanders::recon_flights::bearing(tail, (*ex, *ez)) {
                        // An aircraft's second click is a bearing: clamping it would bend it.
                        Some(yaw) if flown => {
                            *ex = *target_x + yaw.psin() * BEARING_ARM_M;
                            *ez = *target_z + yaw.pcos() * BEARING_ARM_M;
                        }
                        _ => cl(ex, ez),
                    }
                }
            }
            SimCommand::QueueOrder {
                order:
                    crate::protocol::QueuedOrder::Move { x, z, .. }
                    | crate::protocol::QueuedOrder::AttackMove { x, z }
                    | crate::protocol::QueuedOrder::ReverseMove { x, z }
                    | crate::protocol::QueuedOrder::BuildFieldDefense { x, z, .. },
                ..
            } => cl(x, z),
            _ => {}
        }
        Some(out)
    }

    /// After a command ran: note which sandbag walls Conscripts just laid.
    pub(crate) fn m21_after_command(&mut self, cmd: &SimCommand, defenses_before: usize) {
        let SimCommand::BuildFieldDefense { squad_id, .. } = cmd else {
            return;
        };
        let conscript = self.squads.get(squad_id).is_some_and(lays_wide_sandbags);
        if !conscript {
            return;
        }
        let new_ids: Vec<u32> = self.field_defenses
            [defenses_before.min(self.field_defenses.len())..]
            .iter()
            .filter(|d| d.kind == FieldDefenseKind::Sandbags)
            .map(|d| d.id)
            .collect();
        self.m21.wide_sandbags.extend(new_ids);
    }

    /// The four lane-A commands.
    pub(crate) fn m21_apply_command(&mut self, player_id: PlayerId, cmd: &SimCommand) {
        match *cmd {
            SimCommand::CancelReinforce { squad_id } => self.cancel_reinforce(player_id, squad_id),
            SimCommand::VaultCover { squad_id, x, z } => {
                self.order_vault_cover(player_id, squad_id, x, z)
            }
            SimCommand::PlantTripwireFlare { squad_id, x, z } => {
                self.order_tripwire_flare(player_id, squad_id, x, z)
            }
            SimCommand::TargetWeakPoint {
                squad_id,
                target_id,
            } => self.order_target_weak_point(player_id, squad_id, target_id),
            _ => {}
        }
    }

    fn cancel_reinforce(&mut self, player_id: PlayerId, squad_id: SquadId) {
        let Some(faction) = self.players.get(player_id as usize).map(|p| p.faction) else {
            return;
        };
        let queued = self
            .squads
            .get(&squad_id)
            .filter(|s| s.owner == player_id)
            .map_or(0, |s| s.reinforce_queue);
        if queued == 0 {
            return;
        }
        let paid = self
            .m21
            .reinforce_paid
            .get_mut(&squad_id)
            .and_then(Vec::pop)
            .unwrap_or_else(|| self.reinforce_cost_and_time(faction, squad_id).0);
        self.players[player_id as usize].resources.manpower += paid;
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.reinforce_queue -= 1;
            if sq.reinforce_queue == 0 {
                sq.reinforce_timer_secs = 0.0;
                sq.reinforce_timer_total_secs = 0.0;
            }
            let (x, z) = (sq.x, sq.z);
            self.push_ticker(x, z, format!("+{paid:.0} MP REFUNDED"), TickerKind::Xp);
        }
    }

    // ---------------------------------------------------------------- per tick

    /// Runs once per tick before movement: vaults, walk-ons, recharges.
    pub(crate) fn m21_step_before_movement(&mut self) {
        self.step_vaults();
        self.step_walk_ons();
        for cd in self
            .m21
            .flare_recharge
            .values_mut()
            .chain(self.m21.weak_point_recharge.values_mut())
        {
            *cd = (*cd - SIM_DT).max(0.0);
        }
    }

    /// Runs once per tick after combat: flares, weak-point shells, crew and reinforce books.
    pub(crate) fn m21_step_after_combat(&mut self) {
        self.step_pending_flares();
        self.step_tripwire_flares();
        self.step_weak_points();
        self.step_crew_rules();
        self.reconcile_m21_books();
    }

    /// Drop book entries for squads that left the match, and paid reinforcements that
    /// arrived (the queue shrank).
    fn reconcile_m21_books(&mut self) {
        let squads = &self.squads;
        self.m21.reinforce_paid.retain(|id, paid| {
            let Some(sq) = squads.get(id) else {
                return false;
            };
            let q = sq.reinforce_queue as usize;
            if paid.len() > q {
                paid.drain(..paid.len() - q);
            }
            !paid.is_empty()
        });
        self.m21
            .flare_recharge
            .retain(|id, cd| *cd > 0.0 && squads.contains_key(id));
        self.m21
            .weak_point_recharge
            .retain(|id, cd| *cd > 0.0 && squads.contains_key(id));
        self.m21.walk_ons.retain(|id, _| squads.contains_key(id));
    }
}

impl crate::Squad {
    /// Hold fire, or fire at will again.
    ///
    /// Milestone 85 (BUG-618): one that walks at somebody it met on an attack-move takes up its
    /// way again; it walked right up to him, silent, and went on from there.
    pub(crate) fn toggle_hold_fire(&mut self) {
        self.hold_fire = !self.hold_fire;
        let onward = matches!(self.order, crate::OrderKind::AttackMove { .. });
        if self.hold_fire && onward && !self.role.is_vehicle() {
            self.target_pos = None;
            self.waypoints.clear();
        }
    }
}

// =======================================================================================
// BUG-166: order targets stay on the map
// =======================================================================================

/// Every ground coordinate and angle `cmd` carries is a finite number. The command gate
/// (`m21_sanitize_command`) drops an order with a NaN or infinite target, and pulls every
/// finite one [`crate::match_play::order_rules::COMMAND_CLAMP_INSET_M`] inside the playable rect: the same
/// rect the one-way border (BUG-104) keeps squads in.
pub fn command_points_finite(cmd: &crate::SimCommand) -> bool {
    use crate::SimCommand as C;
    use crate::protocol::QueuedOrder as Q;
    let ok = |vals: &[f32]| vals.iter().all(|v| v.is_finite());
    match cmd {
        C::Queued(inner) => command_points_finite(inner),
        C::Move { x, z, facing, .. } => ok(&[*x, *z]) && facing.is_none_or(f32::is_finite),
        C::BuildFieldDefense { x, z, yaw, .. } | C::BuildRetailConstruction { x, z, yaw, .. } => {
            ok(&[*x, *z, *yaw])
        }
        C::CallOffMapDirectional {
            x, z, heading_rad, ..
        } => ok(&[*x, *z, *heading_rad]),
        C::BuildStructure { x, z, .. }
        | C::SendSwsTruck { x, z, .. }
        | C::AttackMove { x, z, .. }
        | C::AttackGround { x, z, .. }
        | C::ReverseMove { x, z, .. }
        | C::SetRallyPoint { x, z, .. }
        | C::SetBuildingRally { x, z, .. }
        | C::SetBuildingRallyPoint { x, z, .. }
        | C::ThrowSmoke { x, z, .. }
        | C::ThrowGrenade { x, z, .. }
        | C::ThrowAtGrenade { x, z, .. }
        | C::UseCommanderAbility { x, z, .. }
        | C::UseRetailCommanderAbility { x, z, .. }
        | C::Barrage { x, z, .. }
        | C::PlaceRadioBeacon { x, z, .. }
        | C::VaultCover { x, z, .. }
        | C::PlantTripwireFlare { x, z, .. }
        | C::FireBaseArtillery { x, z, .. }
        | C::TacticalPing { x, z, .. }
        | C::VaultBarrier { x, z, .. } => ok(&[*x, *z]),
        C::CreepingBarrage {
            start_x,
            start_z,
            end_x,
            end_z,
            ..
        }
        | C::UseDirectionalCommanderAbility {
            start_x,
            start_z,
            end_x,
            end_z,
            ..
        } => ok(&[*start_x, *start_z, *end_x, *end_z]),
        C::ActivateSquadAbility {
            target_x,
            target_z,
            end_x,
            end_z,
            ..
        } => {
            ok(&[*target_x, *target_z])
                && end_x.is_none_or(f32::is_finite)
                && end_z.is_none_or(f32::is_finite)
        }
        C::FaceGarrison { yaw, .. } => yaw.is_finite(),
        C::QueueOrder { order, .. } => match order {
            Q::Move { x, z, facing } => ok(&[*x, *z]) && facing.is_none_or(f32::is_finite),
            Q::AttackMove { x, z }
            | Q::ReverseMove { x, z }
            | Q::BuildFieldDefense { x, z, .. } => ok(&[*x, *z]),
            _ => true,
        },
        _ => true,
    }
}
