//! Shift-queued typed orders and Hold Position.
//!
//! *  **Queued orders.** [`crate::SimCommand::QueueOrder`] carries a typed [`QueuedOrder`]
//!    and rides the existing shift-queue (`Squad::order_queue`, hashed and snapshotted with
//!    the squad): a plain order clears it, a finished order pops the next one.
//!    [`SimWorld::queued_order_waypoints`] gives the renderer the queued ground points.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use crate::*;
use crate::construction::bridges::BRIDGE_MIN_BLAST_DAMAGE;
use crate::construction::mine_sweeping::MineDisarm;
use crate::cover::cover_snapping::nearer_end;
use crate::garrison::garrison_windows::GarrisonAim;
use crate::protocol::QueuedOrder;
use crate::vehicles::sherman_ammo::ShermanAmmoState;
use crate::vehicles::vehicle_wrecks::SalvageJob;

pub(crate) fn mix_u64(h: &mut u64, v: u64) {
    *h ^= v;
    *h = h.wrapping_mul(0x0000_0100_0000_01b3);
}

/// Milestone 44 bookkeeping.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct M44State {
    /// Hull health of damaged wrecks, by wreck id (missing: full).
    #[serde(default)]
    pub wreck_hp: BTreeMap<u32, f32>,
    #[serde(default)]
    pub salvage_jobs: BTreeMap<SquadId, SalvageJob>,
    /// Squads repairing a bridge, by squad id.
    #[serde(default)]
    pub bridge_repairs: BTreeMap<SquadId, u32>,
    #[serde(default)]
    pub sherman_ammo: BTreeMap<SquadId, ShermanAmmoState>,
    #[serde(default)]
    pub hold_position: BTreeSet<SquadId>,
    #[serde(default)]
    pub mine_disarms: BTreeMap<SquadId, MineDisarm>,
    #[serde(default)]
    pub garrison_aim: BTreeMap<SquadId, GarrisonAim>,
    /// Nav cells a collapsed bridge closed, to reopen as they were: `(index, cell, crush,
    /// hedge)`.
    #[serde(default)]
    pub bridge_nav: BTreeMap<u32, Vec<(u32, u8, u8, bool)>>,
    #[serde(default)]
    pub next_bridge_id: u32,
}

impl SimWorld {
    // ------------------------------------------------------------- 1. queued orders

    /// The [`SimCommand`] a [`QueuedOrder`] stands for.
    pub fn queued_order_command(&self, squad_id: SquadId, order: &QueuedOrder) -> SimCommand {
        match *order {
            QueuedOrder::Move { x, z, facing } => SimCommand::Move {
                squad_id,
                x,
                z,
                facing,
            },
            QueuedOrder::AttackMove { x, z } => SimCommand::AttackMove { squad_id, x, z },
            QueuedOrder::ReverseMove { x, z } => SimCommand::ReverseMove { squad_id, x, z },
            QueuedOrder::Capture { point_id } => SimCommand::Capture { squad_id, point_id },
            QueuedOrder::Garrison { building_id } => SimCommand::Garrison {
                squad_id,
                building_id,
            },
            QueuedOrder::BuildFieldDefense { kind, x, z } => {
                // Face away from where the squad is queueing it from.
                let yaw = self
                    .squads
                    .get(&squad_id)
                    .map(|s| {
                        let (dx, dz) = (x - s.x, z - s.z);
                        if dx * dx + dz * dz > 0.01 {
                            dx.patan2(dz)
                        } else {
                            s.facing_yaw
                        }
                    })
                    .unwrap_or(0.0);
                SimCommand::BuildFieldDefense {
                    squad_id,
                    kind,
                    x,
                    z,
                    yaw,
                }
            }
            QueuedOrder::SalvageWreck { wreck_id } => {
                SimCommand::SalvageWreck { squad_id, wreck_id }
            }
            QueuedOrder::RepairBridge { bridge_id } => SimCommand::RepairBridge {
                squad_id,
                bridge_id,
            },
        }
    }

    /// [`SimCommand::QueueOrder`] as the [`SimCommand::Queued`] it rides on.
    pub(crate) fn m44_expand_command(&self, cmd: &SimCommand) -> Option<SimCommand> {
        match cmd {
            SimCommand::QueueOrder { squad_id, order } => Some(SimCommand::Queued(Box::new(
                self.queued_order_command(*squad_id, order),
            ))),
            _ => None,
        }
    }

    /// Ground point of one order, for the queued-order preview.
    fn order_ground_point(&self, cmd: &SimCommand) -> Option<(f32, f32)> {
        match cmd {
            SimCommand::Queued(inner) => self.order_ground_point(inner),
            SimCommand::QueueOrder { squad_id, order } => {
                self.order_ground_point(&self.queued_order_command(*squad_id, order))
            }
            SimCommand::Move { x, z, .. }
            | SimCommand::AttackMove { x, z, .. }
            | SimCommand::ReverseMove { x, z, .. }
            | SimCommand::AttackGround { x, z, .. }
            | SimCommand::BuildFieldDefense { x, z, .. }
            | SimCommand::BuildRetailConstruction { x, z, .. } => Some((*x, *z)),
            SimCommand::Capture { point_id, .. } => self
                .points
                .iter()
                .find(|p| p.id == *point_id)
                .map(|p| (p.x, p.z)),
            SimCommand::Garrison { building_id, .. } => self
                .world_buildings
                .iter()
                .find(|b| b.id == *building_id)
                .map(|b| (b.x, b.z)),
            SimCommand::ConstructBuilding { building_id, .. } => self
                .buildings
                .iter()
                .find(|b| b.id == *building_id)
                .map(|b| (b.x, b.z)),
            SimCommand::SalvageWreck { wreck_id, .. } => self
                .salvage_site(*wreck_id, 0.0, 0.0)
                .map(|w| (w.0, w.1)),
            SimCommand::RepairBridge {
                squad_id,
                bridge_id,
            } => {
                let from = self
                    .squads
                    .get(squad_id)
                    .map(|s| (s.x, s.z))
                    .unwrap_or((0.0, 0.0));
                self.bridges
                    .iter()
                    .find(|b| b.id == *bridge_id)
                    .map(|b| nearer_end(b, from))
            }
            SimCommand::AttackSquad { target_id, .. } => {
                self.squads.get(target_id).map(|t| (t.x, t.z))
            }
            _ => None,
        }
    }

    /// Ground points of `squad_id`'s shift-queued orders, in the order they will run (the
    /// current order's destination not included: draw from the squad through its
    /// `target_pos` and then these). Orders with no place (upgrades, toggles) are skipped.
    pub fn queued_order_waypoints(&self, squad_id: SquadId) -> Vec<(f32, f32)> {
        self.squads
            .get(&squad_id)
            .map(|s| {
                s.order_queue
                    .iter()
                    .filter_map(|c| self.order_ground_point(c))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Whether a Milestone 44 job (salvage, bridge repair) still occupies the squad, so the
    /// shift-queue waits for it.
    pub fn m44_squad_busy(&self, squad_id: SquadId) -> bool {
        self.m44.salvage_jobs.contains_key(&squad_id)
            || self.m44.bridge_repairs.contains_key(&squad_id)
            || self.m70.wire_cuts.contains_key(&squad_id)
    }

    /// A plain order ends whatever Milestone 44 job the squad had.
    pub(crate) fn m44_cancel_jobs(&mut self, squad_id: SquadId) {
        self.m44.salvage_jobs.remove(&squad_id);
        self.m44.bridge_repairs.remove(&squad_id);
        self.end_wire_cut(squad_id);
    }

    /// Apply a Milestone 44 command. Returns `false` for commands it does not handle.
    pub(crate) fn m44_apply_command(&mut self, player_id: PlayerId, cmd: &SimCommand) -> bool {
        match *cmd {
            SimCommand::SalvageWreck { squad_id, wreck_id } => {
                self.order_salvage_wreck(player_id, squad_id, wreck_id)
            }
            SimCommand::RepairBridge {
                squad_id,
                bridge_id,
            } => self.order_repair_bridge(player_id, squad_id, bridge_id),
            SimCommand::ToggleShermanAmmo { squad_id } => {
                self.toggle_sherman_ammo(player_id, squad_id);
            }
            SimCommand::ToggleHoldPosition { squad_id } => {
                self.toggle_hold_position(player_id, squad_id)
            }
            SimCommand::QueueOrder {
                squad_id,
                ref order,
            } => {
                // Only reached when the command skipped `apply_commands` (a queue pop).
                let inner = self.queued_order_command(squad_id, order);
                self.apply_command_now(player_id, &inner);
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn m44_walk_to(&mut self, squad_id: SquadId, x: f32, z: f32) {
        let Some((sx, sz, agent)) = self
            .squads
            .get(&squad_id)
            .map(|s| (s.x, s.z, s.nav_agent()))
        else {
            return;
        };
        let path = self.nav.find_path_for(sx, sz, x, z, agent);
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.order = OrderKind::None;
            sq.capturing_point = None;
            sq.waypoints = if path.is_empty() { vec![(x, z)] } else { path };
            sq.target_pos = sq.waypoints.first().copied();
        }
    }

    pub(crate) fn m44_stop_walking(&mut self, squad_id: SquadId) {
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.waypoints.clear();
            sq.target_pos = None;
            sq.cur_speed = 0.0;
        }
    }

    /// Whether `squad_id` holds position ([`SimCommand::ToggleHoldPosition`]).
    pub fn is_holding_position(&self, squad_id: SquadId) -> bool {
        self.m44.hold_position.contains(&squad_id)
    }

    fn toggle_hold_position(&mut self, player_id: PlayerId, squad_id: SquadId) {
        let Some(sq) = self
            .squads
            .get(&squad_id)
            .filter(|s| s.owner == player_id && s.models > 0)
        else {
            return;
        };
        let (x, z) = (sq.x, sq.z);
        let on = !self.m44.hold_position.remove(&squad_id);
        if on {
            self.m44.hold_position.insert(squad_id);
            if let Some(sq) = self.squads.get_mut(&squad_id) {
                sq.waypoints.clear();
                sq.target_pos = None;
                sq.capturing_point = None;
                if matches!(
                    sq.order,
                    OrderKind::AttackSquad(_) | OrderKind::AttackMove { .. }
                ) {
                    sq.order = OrderKind::None;
                }
            }
        }
        self.push_ticker(
            x,
            z,
            if on {
                "HOLDING POSITION"
            } else {
                "FREE TO MOVE"
            },
            TickerKind::Bounce,
        );
    }

    /// Before movement: a squad holding position does not chase a target out of range.
    pub(crate) fn step_m44_before_movement(&mut self) {
        self.m44
            .hold_position
            .retain(|id| self.squads.get(id).is_some_and(|s| s.models > 0));
        let held: Vec<SquadId> = self.m44.hold_position.iter().copied().collect();
        for id in held {
            let Some(sq) = self.squads.get(&id) else {
                continue;
            };
            let OrderKind::AttackSquad(t) = sq.order else {
                continue;
            };
            let range = sq.weapon.range_far.max(1.0);
            let out_of_range = self
                .squads
                .get(&t)
                .is_none_or(|e| e.models == 0 || dist_sq(e.x, e.z, sq.x, sq.z) > range * range);
            if out_of_range && let Some(sq) = self.squads.get_mut(&id) {
                sq.order = OrderKind::None;
                sq.waypoints.clear();
                sq.target_pos = None;
                sq.cur_speed = 0.0;
            }
        }
    }

    // ------------------------------------------------------------- hooks

    /// A blast also wears down wrecks and bridges.
    pub(crate) fn m44_blast(&mut self, x: f32, z: f32, radius: f32, damage: f32, indirect: bool) {
        self.damage_wrecks_near(x, z, radius, damage, indirect);
        if damage >= BRIDGE_MIN_BLAST_DAMAGE {
            self.damage_bridges_near(x, z, radius, damage);
        }
    }

    /// Milestone 44 per-tick work after movement.
    pub(crate) fn step_m44(&mut self) {
        let live: BTreeSet<u32> = self.wrecks.iter().map(|w| w.id).collect();
        self.m44.wreck_hp.retain(|id, _| live.contains(id));
        self.hold_vehicles_off_bars();
        self.step_salvage();
        self.step_bridge_repairs();
        self.step_sherman_ammo();
        self.step_garrison_windows();
    }

    pub(crate) fn hash_m44(&self, h: &mut u64) {
        let m = &self.m44;
        for (id, hp) in &m.wreck_hp {
            mix_u64(h, u64::from(*id) ^ (u64::from(hp.to_bits()) << 32));
        }
        for (sid, j) in &m.salvage_jobs {
            mix_u64(h, u64::from(*sid) ^ (u64::from(j.wreck_id) << 32));
            mix_u64(h, u64::from(j.progress_secs.to_bits()));
        }
        for (sid, bid) in &m.bridge_repairs {
            mix_u64(h, u64::from(*sid) ^ (u64::from(*bid) << 32));
        }
        for (sid, s) in &m.sherman_ammo {
            mix_u64(h, u64::from(*sid) ^ (u64::from(s.he) << 40));
            mix_u64(
                h,
                u64::from(s.switch_remaining_secs.to_bits())
                    ^ (u64::from(s.recharge_remaining_secs.to_bits()) << 32),
            );
        }
        for sid in &m.hold_position {
            mix_u64(h, 0x4400_0000 ^ u64::from(*sid));
        }
        for (sid, d) in &m.mine_disarms {
            mix_u64(
                h,
                u64::from(*sid) ^ (u64::from(d.defense_id.unwrap_or(u32::MAX)) << 32),
            );
            mix_u64(h, u64::from(d.progress_secs.to_bits()));
        }
        for (sid, a) in &m.garrison_aim {
            mix_u64(
                h,
                u64::from(*sid) ^ (u64::from(a.window_yaw.to_bits()) << 32),
            );
            mix_u64(h, u64::from(a.remaining_secs.to_bits()));
        }
        for b in &self.bridges {
            mix_u64(h, u64::from(b.id) ^ (u64::from(b.destroyed) << 40));
            mix_u64(h, u64::from(b.hp.to_bits()));
        }
    }
}
