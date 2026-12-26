//! Squads that step out of a building one soldier at a time.
//!
//! * **Infiltration Commandos (BUG-406).** `infiltration_commando_squad_mp` loads three
//!   `commando_mp` and the spawn adds two slots (`add_to_squad_loadout_action count 2`):
//!   three of five step out of the building one at a time.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use crate::{SIM_DT, SimWorld, SquadId};
use crate::abilities::smoke_throws::SmokeThrow;
use crate::combat::attack_stance::AttackStance;

/// Soldiers `infiltration_commando_squad_mp` loads (`squad_loadout_ext` `num` 3).
pub const INFILTRATION_COMMANDO_MODELS: u32 = 3;
/// The squad it may reinforce to (`add_to_squad_loadout_action count` 2 on top).
pub const INFILTRATION_COMMANDO_MAX_MODELS: u32 = 5;
/// Seconds between two commandos stepping out of the building: the `unload_seconds` of the
/// houses, one man through the door at a time.
pub const BUILDING_EXIT_INTERVAL_SECS: f32 = crate::garrison::house_doors::DOOR_UNLOAD_SECS;

/// Milestone 75 sim state.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct M75State {
    /// Squads still stepping out of a building one soldier at a time.
    #[serde(default)]
    pub(crate) building_exits: BTreeMap<SquadId, BuildingExit>,
    /// Smoke grenades in the thrower's hand or in the air.
    #[serde(default)]
    pub(crate) smoke_throws: Vec<SmokeThrow>,
}

/// Soldiers of a squad still inside the building it is leaving.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BuildingExit {
    /// Soldiers still inside.
    pub inside: u32,
    /// Seconds until the next one is out.
    pub next_secs: f32,
    /// The door they come out of.
    pub door: (f32, f32),
}

impl SimWorld {
    /// Milestone 75 per-tick work: soldiers stepping out of a building.
    pub(crate) fn step_m75(&mut self) {
        self.step_m75_building_exits();
        self.step_m75_smoke_throws();
    }

    /// BUG-406: one more soldier of a squad leaving a building every
    /// [`BUILDING_EXIT_INTERVAL_SECS`] until all of it is out.
    fn step_m75_building_exits(&mut self) {
        if self.m75.building_exits.is_empty() {
            return;
        }
        let ids: Vec<SquadId> = self.m75.building_exits.keys().copied().collect();
        for id in ids {
            let Some(exit) = self.m75.building_exits.get_mut(&id) else {
                continue;
            };
            let Some(sq) = self.squads.get_mut(&id).filter(|s| s.models > 0) else {
                // The squad died at the door: whoever was inside goes with it.
                self.m75.building_exits.remove(&id);
                continue;
            };
            exit.next_secs -= SIM_DT;
            if exit.next_secs > 1e-4 {
                continue;
            }
            exit.next_secs = BUILDING_EXIT_INTERVAL_SECS;
            exit.inside = exit.inside.saturating_sub(1);
            if sq.models < sq.max_models {
                sq.model_hps.push(sq.hp_per_model);
                sq.models = sq.model_hps.len() as u32;
                while sq.slot_offsets.len() < sq.models as usize {
                    let k = sq.slot_offsets.len();
                    sq.slot_offsets.push(crate::garrison::house_doors::door_spot(k));
                }
                sq.sync_model_origins();
            }
            if exit.inside == 0 {
                self.m75.building_exits.remove(&id);
            }
        }
    }

    /// Soldiers of squad `id` still inside the building it is stepping out of (the
    /// renderer shows only the rest).
    pub fn m75_soldiers_inside(&self, id: SquadId) -> u32 {
        self.m75.building_exits.get(&id).map_or(0, |e| e.inside)
    }

    /// Words of the M75 state for [`SimWorld::state_hash`].
    pub(crate) fn m75_hash_words(&self) -> Vec<u64> {
        let exits = self.m75.building_exits.iter().map(|(id, e)| {
            u64::from(*id)
                ^ (u64::from(e.inside) << 24)
                ^ (u64::from(e.next_secs.to_bits()) << 32)
                ^ 0x7501_0000_0000_0000
        });
        let throws = self.m75.smoke_throws.iter().map(|t| {
            u64::from(t.squad_id)
                ^ (u64::from(t.windup_secs.to_bits()) << 32)
                ^ (u64::from(t.target.0.to_bits()) << 8)
                ^ 0x7502_0000_0000_0000
        });
        // Attack stances steer every attack order: a peer on another stance would drift.
        let stances = self
            .players
            .iter()
            .enumerate()
            .filter(|(_, p)| p.attack_stance != AttackStance::Classic)
            .map(|(i, p)| (i as u64) ^ ((p.attack_stance as u64) << 8) ^ 0x7503_0000_0000_0000)
            .chain(self.squads.values().filter_map(|sq| {
                sq.attack_stance.map(|st| {
                    u64::from(sq.id) ^ ((st as u64) << 40) ^ 0x7504_0000_0000_0000
                })
            }));
        let class_stances = self.players.iter().enumerate().flat_map(|(i, p)| {
            p.class_attack_stances.iter().map(move |(class, stance)| {
                (i as u64)
                    ^ ((*class as u64 + 1) << 16)
                    ^ ((*stance as u64) << 8)
                    ^ 0x7505_0000_0000_0000
            })
        });
        exits.chain(throws).chain(stances).chain(class_stances).collect()
    }
}
