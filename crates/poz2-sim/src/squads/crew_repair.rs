//! The Universal Carrier's Crew Repair.
//!
//! * **Crew Repair (BUG-478).** Retail `uec_self_repair` (`_improved` at Vet 3): usable only
//!   when damaged; for its 15 s the carrier stands with its guns off and heals 2 hit points
//!   a second (4 improved), 8 (16) once out of combat for 3 s; a hit no longer calls it off,
//!   a move or retreat order does. At the end it mends a destroyed engine.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use std::collections::BTreeMap;

use crate::*;
use crate::abilities::at_snares::SnareRelease;
use crate::vehicles::tank_hulls::MapHullProp;

// ---------------------------------------------------------------------------------------
// BUG-478: the Universal Carrier's Crew Repair
// ---------------------------------------------------------------------------------------

/// `uec_self_repair` `duration_time`.
pub const CREW_REPAIR_SECS: f32 = 15.0;
/// `uec_self_repair` `heal_action/amount` (per second) always, and the further amount once
/// out of combat (`required_not in_combat_since 3`).
pub const CREW_REPAIR_HP_PER_SEC: f32 = 2.0;
pub const CREW_REPAIR_CALM_HP_PER_SEC: f32 = 6.0;
/// `uec_self_repair_improved`: 4 and 12.
pub const CREW_REPAIR_IMPROVED_HP_PER_SEC: f32 = 4.0;
pub const CREW_REPAIR_IMPROVED_CALM_HP_PER_SEC: f32 = 12.0;
/// `in_combat_since` of the calm heal (s).
pub const CREW_REPAIR_CALM_SECS: f32 = 3.0;

/// BUG-478: whether `stem` is the Universal Carrier's Crew Repair.
pub fn is_crew_repair_stem(stem: &str) -> bool {
    matches!(stem, "uec_self_repair" | "uec_self_repair_improved")
}

/// A Crew Repair under way.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CrewRepair {
    pub secs_left: f32,
    pub improved: bool,
}

impl SimWorld {
    /// BUG-478: Crew Repair seconds left on `squad_id`, while it repairs.
    pub fn crew_repair_secs_left(&self, squad_id: SquadId) -> Option<f32> {
        self.m84.crew_repairs.get(&squad_id).map(|r| r.secs_left)
    }

    /// BUG-478: retail requirement `required_in_state injured`: the hull is damaged.
    pub(crate) fn m84_crew_repair_allowed(&mut self, squad_id: SquadId) -> bool {
        let Some(sq) = self.squads.get(&squad_id) else {
            return false;
        };
        if sq.models == 0 || sq.retreating || self.m84.crew_repairs.contains_key(&squad_id) {
            return false;
        }
        if sq.total_hp() >= sq.max_hp() - 0.5 {
            let (x, z) = (sq.x, sq.z);
            self.push_ticker(x, z, "NO DAMAGE TO REPAIR", TickerKind::Bounce);
            return false;
        }
        true
    }

    /// BUG-478: begin Crew Repair (paid already): the carrier stops where it is.
    pub(crate) fn m84_start_crew_repair(&mut self, squad_id: SquadId, stem: &str) {
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return;
        };
        sq.waypoints.clear();
        sq.target_pos = None;
        sq.cur_speed = 0.0;
        sq.order = OrderKind::None;
        let (x, z) = (sq.x, sq.z);
        self.m84.crew_repairs.insert(
            squad_id,
            CrewRepair {
                secs_left: CREW_REPAIR_SECS,
                improved: stem.ends_with("_improved"),
            },
        );
        self.push_ticker(x, z, "CREW REPAIRING", TickerKind::Xp);
    }

    /// BUG-478: an order that moves the carrier (`can_interrupt`) ends its Crew Repair.
    pub(crate) fn m84_cancel_repair_on_order(&mut self, player_id: PlayerId, cmd: &SimCommand) {
        use SimCommand as C;
        let id = match cmd {
            C::Move { squad_id, .. }
            | C::AttackMove { squad_id, .. }
            | C::Retreat { squad_id }
            | C::Capture { squad_id, .. }
            | C::Stop { squad_id } => *squad_id,
            _ => return,
        };
        if self.squads.get(&id).is_some_and(|s| s.owner == player_id)
            && self.m84.crew_repairs.remove(&id).is_some()
            && let Some(sq) = self.squads.get(&id)
        {
            let (x, z) = (sq.x, sq.z);
            self.push_ticker(x, z, "REPAIR STOPPED", TickerKind::Bounce);
        }
    }

    /// BUG-478: Crew Repairs heal; one ends after its 15 s, when the hull is whole (retail
    /// `injured` again), or when the carrier moves or retreats.
    pub(crate) fn m84_step_crew_repairs(&mut self) {
        if self.m84.crew_repairs.is_empty() {
            return;
        }
        let calm_ticks = (CREW_REPAIR_CALM_SECS * SIM_TICK_HZ as f32) as u64;
        let tick = self.tick;
        let ids: Vec<SquadId> = self.m84.crew_repairs.keys().copied().collect();
        for id in ids {
            let Some(rep) = self.m84.crew_repairs.get(&id).copied() else {
                continue;
            };
            let Some(sq) = self.squads.get_mut(&id) else {
                self.m84.crew_repairs.remove(&id);
                continue;
            };
            let moving = sq.target_pos.is_some() || !sq.waypoints.is_empty();
            if sq.models == 0 || sq.retreating || moving {
                let (x, z) = (sq.x, sq.z);
                self.m84.crew_repairs.remove(&id);
                if sq.models > 0 {
                    self.push_ticker(x, z, "REPAIR STOPPED", TickerKind::Bounce);
                }
                continue;
            }
            sq.cur_speed = 0.0;
            let calm = sq
                .last_combat_tick
                .is_none_or(|t| tick.saturating_sub(t) >= calm_ticks);
            let rate = match (rep.improved, calm) {
                (false, false) => CREW_REPAIR_HP_PER_SEC,
                (false, true) => CREW_REPAIR_HP_PER_SEC + CREW_REPAIR_CALM_HP_PER_SEC,
                (true, false) => CREW_REPAIR_IMPROVED_HP_PER_SEC,
                (true, true) => {
                    CREW_REPAIR_IMPROVED_HP_PER_SEC + CREW_REPAIR_IMPROVED_CALM_HP_PER_SEC
                }
            };
            let full = sq.hp_per_model;
            let mut left = rate * SIM_DT;
            for hp in &mut sq.model_hps {
                let add = (full - *hp).clamp(0.0, left);
                *hp += add;
                left -= add;
            }
            sq.current_model_hp = sq.model_hps.last().copied().unwrap_or(0.0);
            let whole = sq.model_hps.iter().all(|h| *h >= full - 0.01);
            let secs_left = rep.secs_left - SIM_DT;
            if whole || secs_left <= 0.0 {
                // `end_self_actions`: remove one critical, a destroyed engine first.
                if sq.engine_destroyed {
                    sq.engine_destroyed = false;
                } else if sq.engine_damaged {
                    sq.engine_damaged = false;
                    sq.engine_damaged_ticks = 0;
                }
                let (x, z) = (sq.x, sq.z);
                self.m84.crew_repairs.remove(&id);
                self.push_ticker(x, z, "CREW REPAIR DONE", TickerKind::Xp);
            } else if let Some(r) = self.m84.crew_repairs.get_mut(&id) {
                r.secs_left = secs_left;
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------------------

/// Milestone 84 state.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct M84State {
    /// BUG-478: Crew Repairs under way.
    #[serde(default)]
    pub(crate) crew_repairs: BTreeMap<SquadId, CrewRepair>,
    /// BUG-479: the yard spot each squad retreating to its own HQ runs for.
    #[serde(default)]
    pub(crate) musters: BTreeMap<SquadId, (f32, f32)>,
    /// BUG-481: 25-pounder barrage rounds not fired yet.
    #[serde(default)]
    pub(crate) base_rounds: Vec<crate::indirect::base_artillery::BaseRound>,
    /// BUG-481: red signal smoke on 25-pounder targets.
    #[serde(default)]
    pub(crate) signal_smokes: Vec<crate::indirect::base_artillery::SignalSmoke>,
    /// BUG-474: the snare being released this tick.
    #[serde(skip)]
    pub(crate) release: Option<SnareRelease>,
    /// BUG-473: the map's vehicle props, scanned on the first tick.
    #[serde(skip)]
    pub(crate) map_hull_props: Option<std::sync::Arc<Vec<MapHullProp>>>,
}

impl SimWorld {
    /// Milestone 84 per-tick work.
    pub(crate) fn step_m84(&mut self) {
        self.m84_step_crew_repairs();
        self.m84_step_retreat_arrivals();
        self.m84_step_barrages();
    }

    /// Milestone 84 state hash.
    pub(crate) fn m84_hash(&self, h: &mut u64) {
        for (id, r) in &self.m84.crew_repairs {
            crate::match_play::queued_orders::mix_u64(h, u64::from(*id));
            crate::match_play::queued_orders::mix_u64(h, u64::from(r.secs_left.to_bits()) | (u64::from(r.improved) << 32));
        }
        self.m84b_hash(h);
    }
}
