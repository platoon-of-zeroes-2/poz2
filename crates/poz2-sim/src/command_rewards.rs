//! What earns a player command experience.
//!
//! Retail has four sources and nothing else (`attrib/tuning/tuning.rgd` `reward`, and
//! `income_combat_player_modifier` of the army files):
//!
//! | Source | Command XP |
//! | --- | --- |
//! | Time | 0.3075 a sim tick ([`crate::CP_XP_PASSIVE_PER_TICK`]) |
//! | Killing an enemy soldier or vehicle | its price x `action_point_kill_multiplier` 1 |
//! | Losing one's own to the enemy | its price x `action_point_loss_multiplier` 1 |
//! | Finishing a base building | its price x `action_point_build_multiplier` 1 |
//!
//! A price counts `reward/resource_multiplier`: manpower x1, fuel x5, munitions nothing. A
//! Grenadier is worth 60, a T-34/76 750, and a Command Point costs 1032 throughout. Each man
//! pays as he falls, to the player whose squad killed him and to the one who lost him.
//!
//! Until the second playtest round a capture gave 124 to the whole team (the first Command
//! Point after a minute), a kill paid only with the squad's last man, and losses and buildings
//! paid nothing at all, so ten Command Points took over half an hour.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{BuildingKind, PlayerId, SimWorld, SquadId};

/// Who stood at the end of the last tick, and who hurt whom since.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CommandRewards {
    /// Soldiers (or the vehicle), what one of them is worth, and whose they are.
    seen: BTreeMap<SquadId, (u32, f32, PlayerId)>,
    /// Squads the enemy hurt this tick, by the last player to do so.
    hurt_by: BTreeMap<SquadId, PlayerId>,
}

impl SimWorld {
    /// `player` hurt squad `victim`: whoever falls in it this tick is that player's kill.
    pub(crate) fn note_hurt_by(&mut self, victim: SquadId, player: PlayerId) {
        self.command_rewards.hurt_by.insert(victim, player);
    }

    /// The enemy squad `attacker` (0: a strike or a structure) hurt `victim`.
    pub(crate) fn note_hurt_by_squad(&mut self, victim: SquadId, attacker: SquadId) {
        let owner = self.squads.get(&attacker).map(|a| a.owner).or_else(|| {
            let team = self.squads.get(&victim)?.team;
            self.players.iter().find(|p| p.team != team).map(|p| p.id)
        });
        if let Some(player) = owner {
            self.note_hurt_by(victim, player);
        }
    }

    /// Give `player` `xp` command experience, and the Command Points it fills.
    pub fn earn_command_xp(&mut self, player: PlayerId, xp: f32) {
        let Some(p) = self.players.get_mut(player as usize) else {
            return;
        };
        p.command_xp += xp;
        while p.command_xp >= self.stats.tuning.command_point_cost(p.command_points) {
            p.command_xp -= self.stats.tuning.command_point_cost(p.command_points);
            p.command_points = p.command_points.saturating_add(1);
        }
    }

    /// A base building of `owner` fell: its price to him and, shared, to the enemy.
    pub(crate) fn pay_for_building(&mut self, owner: PlayerId, kind: BuildingKind) {
        let Some((faction, team)) = self.players.get(owner as usize).map(|p| (p.faction, p.team)) else {
            return;
        };
        let xp = crate::building_construction_xp(&self.stats.tuning, faction, kind) as f32;
        let enemies: Vec<PlayerId> =
            self.players.iter().filter(|p| p.team != team).map(|p| p.id).collect();
        for &e in &enemies {
            self.earn_command_xp(e, xp / enemies.len() as f32);
        }
        self.earn_command_xp(owner, xp);
    }

    /// Per tick, after the fighting: pay for the men and vehicles that fell.
    pub(crate) fn step_command_rewards(&mut self) {
        let hurt = std::mem::take(&mut self.command_rewards.hurt_by);
        for (id, killer) in hurt {
            let Some(&(stood, value, owner)) = self.command_rewards.seen.get(&id) else {
                continue;
            };
            let left = self.squads.get(&id).map_or(0, |s| s.models);
            let worth = stood.saturating_sub(left) as f32 * value;
            if worth > 0.0 {
                self.earn_command_xp(killer, worth);
                self.earn_command_xp(owner, worth);
            }
        }
        self.command_rewards.seen = self
            .squads
            .values()
            .filter(|s| s.models > 0 && !s.abandoned_vehicle)
            .map(|s| (s.id, (s.models, s.xp_value_per_hp(&self.stats.tuning) * s.hp_per_model, s.owner)))
            .collect();
    }
}
