//! Milestone 71 (sim lane): what the AI is told about its team and about mines.
//!
//! * **BUG-303, lanes.** [`M71Observation::seats`] (the public start positions) and
//!   [`M71Observation::allies`] (the teammates' squads, which every player sees) let each AI
//!   of a team work out its own lane and see where its teammates already are
//!   ([`crate::ai_team_lanes::LanePlan`]).
//! * **BUG-304, mines.** [`M71Observation::mine_options`] is what each engineer may lay now,
//!   read from its own retail menu; [`M71Observation::mine_spots`] are places on the ground
//!   vehicles really drive over on the way to a point. The routes are planned once per match
//!   on the public map and kept in [`M71State`], so they cost nothing afterwards and a
//!   restored snapshot has the same ones.
//!
//! Fog of war holds: [`M71Observation::spotted`] only counts enemies the team sees itself.

use poz2_map::portable_math::PortableMath;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::construction::retail_constructions::{
    construction_runtime, ConstructionRuntime, MineTrigger,
};
use crate::pathing::NavAgent;
use crate::protocol::FieldDefenseKind;
use crate::{
    OrderKind, PlayerId, PointId, SIM_TICK_HZ, SimWorld, SquadId, SquadRole, TeamId, dist_sq,
};

/// Mine routes are planned from this tick on (100 s), one point for one team a tick: before
/// the AI lays its first mine, after the opening.
pub const MINE_ROUTES_FROM_TICK: u64 = 100 * SIM_TICK_HZ as u64;
/// How long a squad on an attack-move stands after its last enemy left its range (1 s), and
/// in any case until it has come to a stop.
pub const ATTACK_HOLD_TICKS: u64 = SIM_TICK_HZ as u64;
/// Mines in front of a point lie this far down the enemy's road to it (m).
pub const MINE_FORWARD_M: [f32; 2] = [15.0, 27.0];
/// Mines behind a point lie this far down the road home (m).
pub const MINE_BACKLINE_M: [f32; 2] = [18.0, 32.0];

/// A player's start position (public) and team.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TeamSeat {
    pub player: PlayerId,
    pub team: TeamId,
    pub x: f32,
    pub z: f32,
}

/// A teammate's squad.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AllySquad {
    pub squad_id: SquadId,
    pub owner: PlayerId,
    pub role: SquadRole,
    pub x: f32,
    pub z: f32,
    pub retreating: bool,
}

/// Who a mine is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MineTarget {
    Infantry,
    Vehicles,
    Both,
}

/// A mine one of the player's engineers can lay and pay for right now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MineOption {
    pub squad_id: SquadId,
    /// Blueprint for [`crate::SimCommand::BuildRetailConstruction`].
    pub ebp: String,
    pub cost_mun: f32,
    pub target: MineTarget,
}

/// Which side of a point a mine spot lies on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MineSide {
    /// On the enemy's road to the point.
    Forward,
    /// On the road from the point to the team's base.
    Backline,
}

/// A place on a road to or from a capture point where a mine belongs.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MineSpot {
    pub point_id: PointId,
    pub team: TeamId,
    pub side: MineSide,
    pub x: f32,
    pub z: f32,
    /// Heading along the road (rad, `atan2(dz, dx)`).
    pub yaw: f32,
}

/// Milestone 71 sim state.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct M71State {
    /// Mine spots found so far, for both teams.
    #[serde(default)]
    pub(crate) mine_spots: Vec<MineSpot>,
    /// Roads planned so far (two teams per point).
    #[serde(default)]
    pub(crate) roads_done: u32,
    /// When each squad on an attack-move last had an enemy in range (BUG-317).
    #[serde(default)]
    pub(crate) held: BTreeMap<SquadId, u64>,
    /// Squads the stall guard caught running on the spot so far (BUG-305). The soak report
    /// prints it: a squad stopped there never counts as stuck, but something held it up.
    #[serde(default)]
    pub bounced: u32,
}

/// Milestone 71 observation fields ([`crate::PlayerObservation::m71`]).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct M71Observation {
    /// Every player's start position, in player order.
    #[serde(default)]
    pub seats: Vec<TeamSeat>,
    /// The teammates' living squads.
    #[serde(default)]
    pub allies: Vec<AllySquad>,
    /// Enemy heavy tanks in sight (hulls of the heavy crush class).
    #[serde(default)]
    pub heavy_armor: Vec<SquadId>,
    #[serde(default)]
    pub mine_options: Vec<MineOption>,
    #[serde(default)]
    pub mine_spots: Vec<MineSpot>,
    /// Mines of the team, laid or being laid.
    #[serde(default)]
    pub team_mines: Vec<(f32, f32)>,
    /// How many of them are the player's own.
    #[serde(default)]
    pub own_mines: u32,
    /// Own squads laying a mine that stand, or whose mine lies, in the sight of an enemy
    /// squad the team sees.
    #[serde(default)]
    pub spotted: Vec<SquadId>,
    /// Enemy squads in sight that carry a mine sweeper.
    #[serde(default)]
    pub enemy_sweepers: Vec<SquadId>,
    /// Own cars on wheels: they need room to turn round (BUG-322).
    #[serde(default)]
    pub wheeled: Vec<SquadId>,
    /// Own squads on foot that crawl the last [`CRAWL_LEFT_M`] to their goal, through barbed
    /// wire for one (BUG-324).
    #[serde(default)]
    pub crawling_in: Vec<SquadId>,
}

/// BUG-324: a squad on foot slower than this (m/s) crawls.
pub const CRAWL_MPS: f32 = 1.0;
/// BUG-324: a crawling squad this near its goal (m) is nearly there.
pub const CRAWL_LEFT_M: f32 = 5.0;

/// Who the mine `ebp` is for, or `None` when it is no mine.
pub fn mine_target(ebp: &str) -> Option<MineTarget> {
    match construction_runtime(ebp) {
        ConstructionRuntime::Mine(p) => Some(match p.trigger {
            MineTrigger::Infantry => MineTarget::Infantry,
            MineTrigger::Vehicles => MineTarget::Vehicles,
            MineTrigger::InfantryAndLightVehicles => MineTarget::Both,
        }),
        ConstructionRuntime::Field(FieldDefenseKind::LandMine) => Some(MineTarget::Both),
        ConstructionRuntime::Field(FieldDefenseKind::TellerMine) => Some(MineTarget::Vehicles),
        ConstructionRuntime::Field(FieldDefenseKind::SMineField) => Some(MineTarget::Infantry),
        _ => None,
    }
}

/// The spot `back` metres before the end of `route`, and the heading of the road there.
/// `None` when the route is shorter than twice that: such a spot lies in a base.
fn spot_before_end(route: &[(f32, f32)], back: f32) -> Option<(f32, f32, f32)> {
    let total: f32 = route
        .windows(2)
        .map(|w| dist_sq(w[0].0, w[0].1, w[1].0, w[1].1).sqrt())
        .sum();
    if total < back * 2.0 {
        return None;
    }
    let mut left = back;
    for w in route.windows(2).rev() {
        let (a, b) = (w[0], w[1]);
        let len = dist_sq(a.0, a.1, b.0, b.1).sqrt();
        if len >= left && len > 1e-3 {
            let t = left / len;
            return Some((
                b.0 + (a.0 - b.0) * t,
                b.1 + (a.1 - b.1) * t,
                (b.1 - a.1).patan2(b.0 - a.0),
            ));
        }
        left -= len;
    }
    None
}

impl SimWorld {
    /// BUG-317: a squad that stopped to fight on an attack-move stands for
    /// [`ATTACK_HOLD_TICKS`] after its last enemy left its range. With the enemy right at the
    /// edge, a Sherman behind a friendly Cromwell drove up, stopped and was nudged back out
    /// of range three times a second. A gun crew, which has to pack up first, waits longer
    /// ([`crate::combat::team_weapon_pack_up::GUN_HOLD_TICKS`]).
    pub(crate) fn keep_attack_move_holds(&mut self, holds: &mut BTreeSet<SquadId>) {
        let now = self.tick;
        let squads = &self.squads;
        // A hull still rolling to its stop finishes that first.
        self.m71.held.retain(|id, t| {
            let gone = now.saturating_sub(*t);
            let crew = squads.get(id).is_some_and(|s| s.role.is_team_weapon());
            gone < ATTACK_HOLD_TICKS
                || crew && gone < crate::combat::team_weapon_pack_up::GUN_HOLD_TICKS
                || gone < 4 * ATTACK_HOLD_TICKS
                    && squads
                        .get(id)
                        .is_some_and(|s| s.target_pos.is_none() && s.cur_speed > 0.05)
        });
        self.m71.held.extend(holds.iter().map(|id| (*id, now)));
        holds.extend(self.m71.held.keys().filter(|id| {
            self.squads.get(id).is_some_and(|s| {
                s.target_pos.is_none()
                    && !s.retreating
                    && matches!(s.order, crate::OrderKind::AttackMove { .. })
                    && self.m60_close_quarters(s).is_none()
            })
        }));
    }

    /// Milestone 71 (BUG-325): whether the squad is on an attack-move to `(x, z)` already and
    /// walks at enemy infantry it met on the way (`m60` close quarters). The AI repeats such
    /// an order every half second while it wants the squad there; each repeat used to set
    /// the squad back on the road, and half a second later it turned on the enemy again.
    pub(crate) fn m71_closing_on_that_way(
        &self,
        player_id: PlayerId,
        squad_id: SquadId,
        x: f32,
        z: f32,
    ) -> bool {
        self.squads.get(&squad_id).is_some_and(|s| {
            s.owner == player_id
                && !s.retreating
                && s.target_pos.is_some()
                && matches!(s.order, OrderKind::AttackMove { x: ox, z: oz } if dist_sq(ox, oz, x, z) <= 0.1 * 0.1)
                && matches!(self.m60_close_quarters(s), Some(crate::combat::close_quarters::CloseQuarters::Close { .. }))
        })
    }

    pub(crate) fn step_m71(&mut self) {
        if self.tick < MINE_ROUTES_FROM_TICK
            || self.m71.roads_done as usize >= self.points.len() * 2
        {
            return;
        }
        let n = self.m71.roads_done as usize;
        self.m71.roads_done += 1;
        let spots = self.plan_mine_road(n / 2, (n % 2) as TeamId);
        self.m71.mine_spots.extend(spots);
    }

    /// The mine spots of `team` round point `index`: on the road of the nearest enemy HQ to
    /// it and on the road home from it.
    fn plan_mine_road(&self, index: usize, team: TeamId) -> Vec<MineSpot> {
        let Some(pt) = self.points.get(index) else {
            return Vec::new();
        };
        if self.point_in_hq_sector(pt.x, pt.z, None) {
            return Vec::new();
        }
        let hq = |own: bool| {
            self.players
                .iter()
                .filter(|p| (p.team == team) == own)
                .min_by(|a, b| {
                    dist_sq(a.hq_x, a.hq_z, pt.x, pt.z)
                        .total_cmp(&dist_sq(b.hq_x, b.hq_z, pt.x, pt.z))
                        .then(a.id.cmp(&b.id))
                })
                .map(|p| (p.hq_x, p.hq_z))
        };
        let mut out = Vec::new();
        for (side, from, backs) in [
            (MineSide::Forward, hq(false), MINE_FORWARD_M),
            (MineSide::Backline, hq(true), MINE_BACKLINE_M),
        ] {
            let Some((fx, fz)) = from else { continue };
            let mut route = vec![(fx, fz)];
            route.extend(
                self.nav
                    .find_path_for(fx, fz, pt.x, pt.z, NavAgent::Tracked),
            );
            for back in backs {
                let Some((x, z, yaw)) = spot_before_end(&route, back) else {
                    continue;
                };
                if !self.nav.is_blocked_world_for(x, z, NavAgent::Infantry) {
                    out.push(MineSpot {
                        point_id: pt.id,
                        team,
                        side,
                        x,
                        z,
                        yaw,
                    });
                }
            }
        }
        out
    }

    /// The [`M71Observation`] of `player_id`.
    pub(crate) fn m71_observation(&self, player_id: PlayerId) -> M71Observation {
        let Some(player) = self.players.get(player_id as usize) else {
            return M71Observation::default();
        };
        let team = player.team;
        let seen_foes: Vec<&crate::Squad> = self
            .squads
            .values()
            .filter(|s| s.team != team && s.models > 0 && s.boarded_in.is_none())
            .filter(|s| self.is_squad_visible_to_team(s.id, team))
            .collect();
        let mines = || {
            self.field_defenses
                .iter()
                .filter(|d| d.team == team && !d.destroyed && d.kind.is_mine())
        };
        // Who is laying a mine, where the squad stands and where the mine goes.
        let spotted = self
            .squads
            .values()
            .filter(|s| s.owner == player_id && s.models > 0)
            .filter_map(|s| match s.order {
                OrderKind::ConstructDefense(id) => mines().find(|d| d.id == id).map(|d| (s, d)),
                _ => None,
            })
            .filter(|(s, d)| {
                seen_foes.iter().any(|f| {
                    self.squad_sees_point(f, s.x, s.z) || self.squad_sees_point(f, d.x, d.z)
                })
            })
            .map(|(s, _)| s.id)
            .collect();
        let mun = player.resources.munitions;
        let may_lay = self.tick >= MINE_ROUTES_FROM_TICK;
        let mine_options =
            self.squads
                .values()
                .filter(|s| {
                    may_lay
                        && s.owner == player_id
                        && s.role == SquadRole::Pioneer
                        && s.models > 0
                        && !s.retreating
                })
                .flat_map(|s| {
                    self.squad_retail_constructions(s.id)
                        .into_iter()
                        .filter_map(move |v| {
                            let target = mine_target(&v.spec.ebp)?;
                            (v.unlocked && v.simulated && v.affordable && v.cost_mun <= mun)
                                .then_some(MineOption {
                                    squad_id: s.id,
                                    ebp: v.spec.ebp,
                                    cost_mun: v.cost_mun,
                                    target,
                                })
                        })
                })
                .collect();
        M71Observation {
            seats: self
                .players
                .iter()
                .map(|p| TeamSeat {
                    player: p.id,
                    team: p.team,
                    x: p.hq_x,
                    z: p.hq_z,
                })
                .collect(),
            allies: self
                .squads
                .values()
                .filter(|s| s.team == team && s.owner != player_id && s.models > 0)
                .map(|s| AllySquad {
                    squad_id: s.id,
                    owner: s.owner,
                    role: s.role,
                    x: s.x,
                    z: s.z,
                    retreating: s.retreating,
                })
                .collect(),
            heavy_armor: seen_foes
                .iter()
                .filter(|s| s.crush_tier() == Some(crate::CrushTier::Heavy))
                .map(|s| s.id)
                .collect(),
            mine_options,
            mine_spots: self
                .m71
                .mine_spots
                .iter()
                .filter(|m| m.team == team)
                .copied()
                .collect(),
            team_mines: mines().map(|d| (d.x, d.z)).collect(),
            own_mines: mines().filter(|d| d.owner == player_id).count() as u32,
            spotted,
            enemy_sweepers: seen_foes
                .iter()
                .filter(|s| s.has_minesweeper)
                .map(|s| s.id)
                .collect(),
            wheeled: self
                .squads
                .values()
                .filter(|s| s.owner == player_id && s.models > 0 && s.uses_wheeled_drive())
                .map(|s| s.id)
                .collect(),
            crawling_in: self
                .squads
                .values()
                .filter(|s| {
                    s.owner == player_id && s.models > 0 && !s.role.is_vehicle() && !s.retreating
                })
                .filter(|s| {
                    s.cur_speed > 0.05 && s.cur_speed <= CRAWL_MPS && s.waypoints.len() <= 1
                })
                .filter(|s| {
                    s.target_pos
                        .is_some_and(|t| dist_sq(t.0, t.1, s.x, s.z) <= CRAWL_LEFT_M * CRAWL_LEFT_M)
                })
                .map(|s| s.id)
                .collect(),
        }
    }
}
