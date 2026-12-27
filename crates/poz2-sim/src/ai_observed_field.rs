//! What the AI is told about mines, sandbags, snares and fighting distance.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use serde::{Deserialize, Serialize};
use crate::{FieldDefenseKind, PlayerId, SimWorld, SquadId};
use crate::combat::close_quarters::close_range_standoff;

// =======================================================================================
// What the AI is told (BUG-169, BUG-174, BUG-175)
// =======================================================================================

/// An enemy mine the observing team remembers ([`SimWorld::team_remembered_mines`]).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ObservedMine {
    pub id: u32,
    pub x: f32,
    pub z: f32,
    pub trigger_radius: f32,
}

/// One of the observer's sandbag walls, standing or still a site.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ObservedSandbag {
    pub id: u32,
    pub x: f32,
    pub z: f32,
    pub yaw: f32,
}

/// The Milestone 60 part of a [`crate::PlayerObservation`]: only what the player may know.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct M60Observation {
    /// Enemy mines the team remembers.
    #[serde(default)]
    pub known_mines: Vec<ObservedMine>,
    /// Own squads carrying a mine sweeper.
    #[serde(default)]
    pub sweepers: Vec<SquadId>,
    /// Own squads that can shell a spot of ground with a mortar or a cannon, and how far (m).
    #[serde(default)]
    pub ground_attackers: Vec<(SquadId, f32)>,
    /// Own sandbag walls (sites too).
    #[serde(default)]
    pub sandbags: Vec<ObservedSandbag>,
    /// Barbed wire of the observer's team, standing or being laid: `(x, z)`.
    #[serde(default)]
    pub team_wire: Vec<(f32, f32)>,
    /// Own squads that may lay barbed wire.
    #[serde(default)]
    pub wire_builders: Vec<SquadId>,
    /// Own squads that can throw their AT snare right now (unlocked, recharged), with its
    /// retail range (m) and munitions price.
    #[serde(default)]
    pub snares: Vec<(SquadId, f32, f32)>,
    /// Own close-range squads (submachine guns, assault rifles, flamethrowers) and the
    /// distance they fight from (m): see [`close_range_standoff`].
    #[serde(default)]
    pub close_range: Vec<(SquadId, f32)>,
    /// Seen enemy squads that fight at close range.
    #[serde(default)]
    pub close_range_enemies: Vec<SquadId>,
    /// The craters within [`CRATER_SEEN_M`] of an own squad, which any of its men can see.
    #[serde(default)]
    pub craters: Vec<ObservedCrater>,
}

/// How far off (m) a squad knows the craters around it.
pub const CRATER_SEEN_M: f32 = 35.0;

/// A crater to take cover in.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ObservedCrater {
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    /// 1 Light, 2 Heavy, as in the map's cover grid.
    pub level: u8,
}

impl SimWorld {
    pub(crate) fn m60_observation(&self, player_id: PlayerId) -> M60Observation {
        let Some(player) = self.players.get(player_id as usize) else {
            return M60Observation::default();
        };
        let (team, faction) = (player.team, player.faction);
        let own = || {
            self.squads
                .values()
                .filter(move |s| s.owner == player_id && s.models > 0)
        };
        let wire = FieldDefenseKind::BarbedWire;
        M60Observation {
            known_mines: self
                .team_remembered_mines(team)
                .iter()
                .map(|m| ObservedMine {
                    id: m.defense_id,
                    x: m.x,
                    z: m.z,
                    trigger_radius: m.trigger_radius,
                })
                .collect(),
            sweepers: own().filter(|s| s.has_minesweeper).map(|s| s.id).collect(),
            ground_attackers: own()
                .filter(|s| {
                    (s.weapon.is_mortar || s.weapon.is_cannon)
                        && crate::combat::attack_ground::squad_can_attack_ground(s)
                })
                .filter(|s| {
                    !crate::squads::retail_roster_tables::primary_holds_auto_fire(
                        s.role,
                        crate::squads::retail_roster_tables::fire_rule(&s.retail_squad, &s.weapon),
                    )
                })
                .map(|s| (s.id, s.weapon.range_far))
                .collect(),
            sandbags: self
                .field_defenses
                .iter()
                .filter(|d| {
                    d.owner == player_id && !d.destroyed && d.kind == FieldDefenseKind::Sandbags
                })
                .map(|d| ObservedSandbag {
                    id: d.id,
                    x: d.x,
                    z: d.z,
                    yaw: d.yaw,
                })
                .collect(),
            team_wire: self
                .field_defenses
                .iter()
                .filter(|d| d.team == team && !d.destroyed && d.kind == wire)
                .map(|d| (d.x, d.z))
                .collect(),
            wire_builders: own()
                .filter(|s| FieldDefenseKind::can_build(faction, s.role, player.commander, wire))
                .map(|s| s.id)
                .collect(),
            snares: own()
                .filter(|s| {
                    self.squad_can_snare(s)
                        && player.resources.munitions >= self.m60_snare_cost(player_id)
                })
                .map(|s| {
                    let snare = crate::stats::retail_at_snare_for_squad(faction, &s.retail_squad);
                    let range = snare.range
                        * self.bulletin_target_mult(
                            player_id,
                            snare.ability,
                            crate::BulletinStat::AbilityRange,
                        );
                    (s.id, range, self.m60_snare_cost(player_id))
                })
                .collect(),
            close_range: own()
                .filter_map(|s| close_range_standoff(s).map(|d| (s.id, d)))
                .collect(),
            close_range_enemies: self
                .squads
                .values()
                .filter(|s| s.team != team && s.models > 0 && close_range_standoff(s).is_some())
                .filter(|s| self.is_squad_visible_to_team(s.id, team))
                .map(|s| s.id)
                .collect(),
            craters: self
                .craters
                .iter()
                .filter(|c| {
                    own().any(|s| {
                        crate::dist_sq(s.x, s.z, c.x, c.z) <= CRATER_SEEN_M * CRATER_SEEN_M
                    })
                })
                .map(|c| ObservedCrater {
                    x: c.x,
                    z: c.z,
                    radius: c.radius,
                    level: if c.heavy_cover { 2 } else { 1 },
                })
                .collect(),
        }
    }
}
