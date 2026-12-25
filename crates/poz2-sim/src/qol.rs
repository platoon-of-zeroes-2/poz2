//! Modern quality-of-life helpers that play for the player: Auto-Reinforce and Auto-Repair.
//!
//! Both are off until a player's client asks for them ([`SimCommand::SetAutoReinforceDefault`]
//! and [`SimCommand::SetAutoRepairDefault`], sent from the client options), so computer
//! players and replays recorded before they existed play exactly as before. One squad can
//! differ from its player's default ([`SimCommand::SetAutoReinforce`],
//! [`SimCommand::SetAutoRepair`]).
//!
//! The host can forbid both for the whole match
//! ([`crate::MatchRules::qol_helpers_allowed`]): the commands are then refused and the
//! helpers never act. Every decision is made from simulation state in squad-id order, so all
//! peers and replays agree.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    OrderKind, PlayerId, SIM_TICK_HZ, SimCommand, SimWorld, Squad, SquadId, dist_sq,
};

/// An idle engineer squad looks this far for a damaged friendly vehicle (metres).
pub const AUTO_REPAIR_RADIUS_M: f32 = 22.0;
/// An auto-repair ends when its vehicle drives this far off (metres).
pub const AUTO_REPAIR_LEASH_M: f32 = 32.0;
/// Seconds without firing or being hit before a squad, or a vehicle, counts as out of combat.
pub const AUTO_REPAIR_CALM_SECS: u64 = 5;
/// Seconds before a squad again goes to a vehicle it could not reach or was called away from.
pub const AUTO_REPAIR_RETRY_SECS: u64 = 30;
/// Hit points a hull must lack before an idle squad walks over to it.
const AUTO_REPAIR_MIN_DAMAGE: f32 = 0.5;

/// Who uses the helpers. Empty (and out of [`SimWorld::state_hash`]) until a player turns
/// one on.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct QolState {
    /// Players whose squads reinforce by themselves unless a squad says otherwise.
    pub auto_reinforce_default: BTreeSet<PlayerId>,
    /// Players whose engineers repair by themselves unless a squad says otherwise.
    pub auto_repair_default: BTreeSet<PlayerId>,
    /// Squads with their own Auto-Reinforce setting.
    pub auto_reinforce: BTreeMap<SquadId, bool>,
    /// Squads with their own Auto-Repair setting.
    pub auto_repair: BTreeMap<SquadId, bool>,
    /// Repairs a squad began by itself: squad to vehicle.
    pub auto_repairing: BTreeMap<SquadId, SquadId>,
    /// The vehicle a squad leaves alone, and until which tick.
    pub repair_retry: BTreeMap<SquadId, (SquadId, u64)>,
}

impl SimWorld {
    /// Whether the host allows Auto-Reinforce and Auto-Repair in this match.
    pub fn qol_helpers_allowed(&self) -> bool {
        self.rules.qol_helpers_allowed
    }

    /// Whether `player_id`'s squads reinforce by themselves unless set otherwise.
    pub fn auto_reinforce_default(&self, player_id: PlayerId) -> bool {
        self.qol_helpers_allowed() && self.qol.auto_reinforce_default.contains(&player_id)
    }

    /// Whether `player_id`'s engineers repair by themselves unless set otherwise.
    pub fn auto_repair_default(&self, player_id: PlayerId) -> bool {
        self.qol_helpers_allowed() && self.qol.auto_repair_default.contains(&player_id)
    }

    /// Whether `squad_id` reinforces by itself.
    pub fn auto_reinforce_enabled(&self, squad_id: SquadId) -> bool {
        self.qol_helpers_allowed()
            && self.squads.get(&squad_id).is_some_and(|sq| {
                !sq.role.is_vehicle()
                    && self
                        .qol
                        .auto_reinforce
                        .get(&squad_id)
                        .copied()
                        .unwrap_or_else(|| self.auto_reinforce_default(sq.owner))
            })
    }

    /// Whether `squad_id` can repair vehicles and does so by itself when idle.
    pub fn auto_repair_enabled(&self, squad_id: SquadId) -> bool {
        self.qol_helpers_allowed()
            && self.squads.get(&squad_id).is_some_and(|sq| {
                self.qol
                    .auto_repair
                    .get(&squad_id)
                    .copied()
                    .unwrap_or_else(|| self.auto_repair_default(sq.owner))
            })
            && self.can_squad_repair_vehicles(squad_id)
    }

    /// Apply one of the four helper commands. Refused when the host forbids the helpers, for
    /// another player's squad, and for a squad that has no use for it.
    pub(crate) fn qol_apply_command(&mut self, player_id: PlayerId, cmd: &SimCommand) {
        if !self.qol_helpers_allowed() || self.players.get(player_id as usize).is_none() {
            return;
        }
        let owned = |id: &SquadId| {
            self.squads
                .get(id)
                .is_some_and(|s| s.owner == player_id && s.models > 0)
        };
        match cmd {
            SimCommand::SetAutoReinforce { squad_id, enabled } => {
                if owned(squad_id) && !self.squads[squad_id].role.is_vehicle() {
                    self.qol.auto_reinforce.insert(*squad_id, *enabled);
                }
            }
            SimCommand::SetAutoRepair { squad_id, enabled } => {
                if owned(squad_id) && self.can_squad_repair_vehicles(*squad_id) {
                    self.qol.auto_repair.insert(*squad_id, *enabled);
                    self.qol.repair_retry.remove(squad_id);
                }
            }
            SimCommand::SetAutoReinforceDefault { enabled } => {
                set_member(&mut self.qol.auto_reinforce_default, player_id, *enabled);
            }
            SimCommand::SetAutoRepairDefault { enabled } => {
                set_member(&mut self.qol.auto_repair_default, player_id, *enabled);
            }
            _ => {}
        }
    }

    /// Run both helpers for this tick (just before reinforcements advance).
    pub(crate) fn step_qol_helpers(&mut self) {
        if !self.qol_helpers_allowed() || self.qol == QolState::default() {
            return;
        }
        self.prune_qol_state();
        self.step_auto_reinforce();
        self.step_auto_repair();
    }

    fn prune_qol_state(&mut self) {
        let squads = &self.squads;
        let alive = |id: &SquadId| squads.get(id).is_some_and(|s| s.models > 0);
        let tick = self.tick;
        self.qol.auto_reinforce.retain(|id, _| alive(id));
        self.qol.auto_repair.retain(|id, _| alive(id));
        self.qol.auto_repairing.retain(|id, _| alive(id));
        self.qol
            .repair_retry
            .retain(|id, (_, until)| alive(id) && tick < *until);
    }

    /// Order one model for every enabled squad that has none on the way, by the same rules
    /// and at the same price as the Reinforce button.
    fn step_auto_reinforce(&mut self) {
        let candidates: Vec<(SquadId, PlayerId)> = self
            .squads
            .values()
            .filter(|sq| {
                sq.models > 0
                    && sq.models < sq.max_models
                    && sq.reinforce_queue == 0
                    && sq.boarded_in.is_none()
                    && !sq.is_pinned()
                    && self.auto_reinforce_enabled(sq.id)
                    && !self.is_entering_battlefield(sq)
            })
            .map(|sq| (sq.id, sq.owner))
            .collect();
        for (squad_id, owner) in candidates {
            // Asked one by one: the squad before may have spent the manpower.
            let ready = self
                .squads
                .get(&squad_id)
                .is_some_and(|sq| self.reinforce_block_reason(sq).is_none());
            if ready {
                self.apply_each_command(owner, &[SimCommand::Reinforce { squad_id }]);
            }
        }
    }

    fn step_auto_repair(&mut self) {
        self.follow_auto_repairs();
        let idle: Vec<(SquadId, PlayerId)> = self
            .squads
            .values()
            .filter(|sq| self.auto_repair_enabled(sq.id) && self.idle_for_auto_repair(sq))
            .map(|sq| (sq.id, sq.owner))
            .collect();
        for (squad_id, owner) in idle {
            let Some(target) = self.auto_repair_target(squad_id) else {
                continue;
            };
            self.order_repair_vehicle(owner, squad_id, target);
            if self.repair_order_of(squad_id) == Some(target) {
                self.qol.auto_repairing.insert(squad_id, target);
            }
        }
    }

    /// Call off the repairs squads began by themselves once either side is in combat, the
    /// vehicle leaves or the helper is turned off. A repair that ended early (an order from
    /// the player, a hull out of reach) is not begun again for a while.
    fn follow_auto_repairs(&mut self) {
        let running: Vec<(SquadId, SquadId)> =
            self.qol.auto_repairing.iter().map(|(a, b)| (*a, *b)).collect();
        for (squad_id, target) in running {
            let still_damaged = self.squads.get(&target).is_some_and(vehicle_needs_repair);
            if self.repair_order_of(squad_id) != Some(target) {
                self.qol.auto_repairing.remove(&squad_id);
                if still_damaged {
                    self.leave_vehicle_alone(squad_id, target);
                }
                continue;
            }
            let keep = self.auto_repair_enabled(squad_id)
                && match (self.squads.get(&squad_id), self.squads.get(&target)) {
                    (Some(sq), Some(t)) => {
                        self.out_of_combat(sq)
                            && self.out_of_combat(t)
                            && dist_sq(sq.x, sq.z, t.x, t.z) <= AUTO_REPAIR_LEASH_M.powi(2)
                    }
                    _ => false,
                };
            if !keep {
                self.qol.auto_repairing.remove(&squad_id);
                if let Some(sq) = self.squads.get_mut(&squad_id) {
                    sq.order = OrderKind::None;
                    sq.target_pos = None;
                    sq.waypoints.clear();
                }
            }
        }
    }

    fn leave_vehicle_alone(&mut self, squad_id: SquadId, target: SquadId) {
        let until = self.tick + AUTO_REPAIR_RETRY_SECS * SIM_TICK_HZ as u64;
        self.qol.repair_retry.insert(squad_id, (target, until));
    }

    /// The player ordered this repair (or ordered it again): the helper no longer minds it.
    pub(crate) fn qol_note_manual_repair(&mut self, squad_id: SquadId) {
        self.qol.auto_repairing.remove(&squad_id);
        self.qol.repair_retry.remove(&squad_id);
    }

    fn repair_order_of(&self, squad_id: SquadId) -> Option<SquadId> {
        match self.squads.get(&squad_id)?.order {
            OrderKind::RepairVehicle(target) => Some(target),
            _ => None,
        }
    }

    fn out_of_combat(&self, sq: &Squad) -> bool {
        sq.last_combat_tick.is_none_or(|t| {
            self.tick.saturating_sub(t) >= AUTO_REPAIR_CALM_SECS * SIM_TICK_HZ as u64
        })
    }

    /// Whether the squad has nothing to do and nobody asked it to stay where it is.
    fn idle_for_auto_repair(&self, sq: &Squad) -> bool {
        sq.models > 0
            && !sq.role.is_vehicle()
            && !Self::squad_has_active_order(sq)
            && sq.order_queue.is_empty()
            && sq.garrisoned_in.is_none()
            && sq.boarded_in.is_none()
            && sq.pending_upgrade.is_none()
            && !sq.hold_fire
            && !sq.is_pinned()
            && self.out_of_combat(sq)
            && self.fighting_position_of(sq.id).is_none()
            && !self.is_holding_position(sq.id)
            && !self.m44_squad_busy(sq.id)
            && !self.is_entering_battlefield(sq)
            && self.idle_auto_capture_point(sq).is_none()
    }

    /// The nearest parked, damaged vehicle of the squad's team that is out of combat (the
    /// lowest id of two as near).
    fn auto_repair_target(&self, squad_id: SquadId) -> Option<SquadId> {
        let sq = self.squads.get(&squad_id)?;
        let avoid = self.qol.repair_retry.get(&squad_id).map(|(target, _)| *target);
        self.squads
            .values()
            .filter(|t| {
                t.id != squad_id
                    && Some(t.id) != avoid
                    && t.team == sq.team
                    && vehicle_needs_repair(t)
                    && !t.abandoned_vehicle
                    && t.target_pos.is_none()
                    && t.waypoints.is_empty()
                    && self.out_of_combat(t)
                    && !self.is_entering_battlefield(t)
            })
            .map(|t| (dist_sq(sq.x, sq.z, t.x, t.z), t.id))
            .filter(|(d2, _)| *d2 <= AUTO_REPAIR_RADIUS_M.powi(2))
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
            .map(|(_, id)| id)
    }

    /// The helper state in [`SimWorld::state_hash`]: nothing until a player uses one, so
    /// hashes of older replays stay what they were.
    pub(crate) fn qol_hash_words(&self) -> Vec<u64> {
        let q = &self.qol;
        if *q == QolState::default() {
            return Vec::new();
        }
        let mut out = vec![0x0051_4F4C];
        for (tag, players) in [(1u64, &q.auto_reinforce_default), (2, &q.auto_repair_default)] {
            out.extend(players.iter().map(|p| tag << 56 | u64::from(*p)));
        }
        for (tag, squads) in [(3u64, &q.auto_reinforce), (4, &q.auto_repair)] {
            out.extend(
                squads
                    .iter()
                    .map(|(id, on)| tag << 56 | u64::from(*on) << 48 | u64::from(*id)),
            );
        }
        for (id, target) in &q.auto_repairing {
            out.extend([5 << 56 | u64::from(*id), u64::from(*target)]);
        }
        for (id, (target, until)) in &q.repair_retry {
            out.extend([6 << 56 | u64::from(*id), u64::from(*target), *until]);
        }
        out
    }
}

fn vehicle_needs_repair(t: &Squad) -> bool {
    t.role.is_vehicle()
        && t.models > 0
        && (t.current_model_hp < t.hp_per_model - AUTO_REPAIR_MIN_DAMAGE || t.engine_damaged)
}

fn set_member(players: &mut BTreeSet<PlayerId>, player_id: PlayerId, member: bool) {
    if member {
        players.insert(player_id);
    } else {
        players.remove(&player_id);
    }
}
