//! Enemy mines a team has seen and remembers.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use serde::{Deserialize, Serialize};
use crate::{dist_sq, FieldDefense, FieldDefenseKind, SimWorld, TeamId};

/// BUG-169. An enemy mine a team knows about although it cannot see it any more: its men
/// watched it being laid, or one of its mine sweepers found it. It stays known until the
/// mine goes off or is cleared ([`SimWorld::team_remembered_mines`]).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RememberedMine {
    /// [`crate::FieldDefense::id`] of the mine.
    pub defense_id: u32,
    pub x: f32,
    pub z: f32,
    pub kind: FieldDefenseKind,
    /// Distance at which the mine goes off (m): keep further away than this.
    pub trigger_radius: f32,
    /// Tick the team learned of it.
    pub seen_tick: u64,
    /// Found by a mine sweeper (`false`: seen being laid).
    pub by_sweeper: bool,
}

/// A blast does this fraction of its damage to a mine at the edge of its radius.
pub const MINE_BLAST_EDGE_FRAC: f32 = 0.25;
/// Trigger distance of an S-mine field's squares from the field's centre (m).
pub const SMINE_FIELD_DANGER_M: f32 = 7.0;

// =======================================================================================
// BUG-169: teams remember enemy mines
// =======================================================================================

impl SimWorld {
    /// Whether a working mine sweeper of `viewer_team` stands close enough to `mine_pos`
    /// (`[x, z]`) to show a mine there ([`crate::MINE_SWEEP_RADIUS`]). This is the live
    /// reveal; [`Self::team_remembered_mines`] is what the team still knows afterwards.
    pub fn is_mine_sweeper_revealed(&self, mine_pos: [f32; 2], viewer_team: u8) -> bool {
        let r2 = crate::MINE_SWEEP_RADIUS * crate::MINE_SWEEP_RADIUS;
        self.squads.values().any(|s| {
            s.team == viewer_team
                && s.models > 0
                && s.has_minesweeper
                && s.boarded_in.is_none()
                && dist_sq(s.x, s.z, mine_pos[0], mine_pos[1]) <= r2
        })
    }

    /// Enemy mines `team` knows about, oldest id first: seen being laid or found by a
    /// sweeper, and not yet gone off or cleared. Renderers draw these for the team even
    /// when no sweeper is near; the AI walks round them and clears them.
    pub fn team_remembered_mines(&self, team: u8) -> Vec<RememberedMine> {
        self.m60
            .remembered_enemy_mines
            .get(&team)
            .map(|m| m.values().copied().collect())
            .unwrap_or_default()
    }

    /// Whether `team` knows about enemy mine `defense_id`.
    pub fn is_mine_remembered_by_team(&self, team: u8, defense_id: u32) -> bool {
        self.m60
            .remembered_enemy_mines
            .get(&team)
            .is_some_and(|m| m.contains_key(&defense_id))
    }

    /// Whether `team` knows where enemy mine `d` is right now: a sweeper shows it
    /// ([`Self::is_field_defense_visible_to_team`]) or the team remembers it.
    pub fn is_mine_known_to_team(&self, team: u8, d: &FieldDefense) -> bool {
        d.kind.is_mine()
            && (self.is_field_defense_visible_to_team(team, d)
                || self.is_mine_remembered_by_team(team, d.id))
    }

    /// The remembered enemy mine of `team` nearest `(x, z)` whose trigger circle, widened
    /// by `margin` metres, holds the point.
    pub fn remembered_mine_near(
        &self,
        team: u8,
        x: f32,
        z: f32,
        margin: f32,
    ) -> Option<RememberedMine> {
        self.m60
            .remembered_enemy_mines
            .get(&team)?
            .values()
            .filter(|m| dist_sq(m.x, m.z, x, z) <= (m.trigger_radius + margin).powi(2))
            .min_by(|a, b| {
                dist_sq(a.x, a.z, x, z)
                    .total_cmp(&dist_sq(b.x, b.z, x, z))
                    .then(a.defense_id.cmp(&b.defense_id))
            })
            .copied()
    }

    /// Distance at which mine `d` goes off (m).
    pub fn mine_trigger_radius(&self, d: &FieldDefense) -> f32 {
        if d.kind == FieldDefenseKind::SMineField {
            SMINE_FIELD_DANGER_M
        } else if self.is_retail_mine(d.id) {
            crate::construction::retail_constructions::RETAIL_MINE_TRIGGER_M
        } else {
            LEGACY_MINE_TRIGGER_M
        }
    }

    /// Per tick: every team forgets mines that are gone and learns the enemy mines it
    /// watches being laid (unfinished or not yet armed, in its sight) or sweeps.
    pub(crate) fn m60_step_mine_memory(&mut self) {
        if self.m60.remembered_enemy_mines.is_empty()
            && !self
                .field_defenses
                .iter()
                .any(|d| d.kind.is_mine() && !d.destroyed)
        {
            return;
        }
        let live: std::collections::BTreeSet<u32> = self
            .field_defenses
            .iter()
            .filter(|d| d.kind.is_mine() && !d.destroyed)
            .map(|d| d.id)
            .collect();
        for mines in self.m60.remembered_enemy_mines.values_mut() {
            mines.retain(|id, _| live.contains(id));
        }
        self.m60.remembered_enemy_mines.retain(|_, m| !m.is_empty());
        let teams: std::collections::BTreeSet<TeamId> =
            self.players.iter().map(|p| p.team).collect();
        let tick = self.tick;
        let mut learned: Vec<(TeamId, RememberedMine)> = Vec::new();
        for d in self
            .field_defenses
            .iter()
            .filter(|d| d.kind.is_mine() && !d.destroyed)
        {
            let being_laid = d.build_progress < 0.999
                || self.retail_placed.get(&d.id).is_some_and(|p| {
                    p.armed_at.is_none_or(|t| tick < t) && self.is_retail_mine(d.id)
                });
            for &team in teams.iter().filter(|&&t| t != d.team) {
                if self.is_mine_remembered_by_team(team, d.id) {
                    continue;
                }
                let by_sweeper = self.is_mine_sweeper_revealed([d.x, d.z], team);
                if by_sweeper || (being_laid && self.is_point_visible_to_team(team, d.x, d.z)) {
                    learned.push((
                        team,
                        RememberedMine {
                            defense_id: d.id,
                            x: d.x,
                            z: d.z,
                            kind: d.kind,
                            trigger_radius: self.mine_trigger_radius(d),
                            seen_tick: tick,
                            by_sweeper,
                        },
                    ));
                }
            }
        }
        for (team, mine) in learned {
            self.m60
                .remembered_enemy_mines
                .entry(team)
                .or_default()
                .insert(mine.defense_id, mine);
        }
    }

    /// A blast of `max_dmg` and `radius` at `(x, z)` damages every mine inside it, whoever
    /// laid it (once it is finished): full damage at the centre, [`MINE_BLAST_EDGE_FRAC`] at the edge. A mine
    /// that loses its hitpoints is destroyed without going off, so a mortar shell, a tank's
    /// HE round or a grenade clears a known mine from a safe distance.
    pub(crate) fn m60_blast_on_mines(&mut self, x: f32, z: f32, radius: f32, max_dmg: f32) {
        if max_dmg <= 0.0 || radius <= 0.0 {
            return;
        }
        let hits: Vec<(u32, f32)> = self
            .field_defenses
            .iter()
            .filter(|d| {
                !d.destroyed
                    && matches!(
                        d.kind,
                        FieldDefenseKind::LandMine | FieldDefenseKind::TellerMine
                    )
            })
            // A mine still being dug in is its engineers' business (they are the target).
            .filter(|d| d.build_progress >= 0.999)
            .filter_map(|d| {
                let dist = dist_sq(d.x, d.z, x, z).sqrt();
                if dist <= radius {
                    let dmg = max_dmg * (1.0 - (1.0 - MINE_BLAST_EDGE_FRAC) * dist / radius);
                    Some((d.id, dmg))
                } else {
                    None
                }
            })
            .collect();
        for (id, dmg) in hits {
            self.damage_field_defense(id, dmg);
            if self
                .field_defenses
                .iter()
                .any(|d| d.id == id && d.destroyed)
            {
                self.retail_placed.remove(&id);
            }
        }
    }
}

/// Trigger distance of a hand-built (non-retail) land mine (m).
pub const LEGACY_MINE_TRIGGER_M: f32 = 2.6;
