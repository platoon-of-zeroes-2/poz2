//! Vaulting and climbing fences and walls.
//!
//! * **BUG-105** per-player auto-vault (off by default), explicit vaults and clean detours.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};
use crate::{dist_sq, PlayerId, SimWorld, Squad, SquadId};
use crate::protocol::{FieldDefenseKind, SquadRole};

// =======================================================================================
// BUG-105: vaulting
// =======================================================================================

/// A man climbs a wall from this far (m) before it to as far behind it: three quarters of a
/// second at a line infantryman's walk.
pub const CLIMB_REACH_M: f32 = 1.1;
/// How far ahead a moving squad looks for a wall in its way (m).
pub const VAULT_LOOKAHEAD_M: f32 = 2.0;
/// A squad that does not vault plans round every sandbag wall within this much (m) of its
/// route (BUG-313).
pub const WALL_ROUTE_LOOK_M: f32 = 30.0;
/// Clearance kept from a wall face when stepping round or landing past it (m).
pub const WALL_CLEARANCE_M: f32 = 1.0;
/// A [`crate::SimCommand::VaultBarrier`] picks the wall within this of the click (m).
pub const VAULT_BARRIER_PICK_M: f32 = 4.0;

/// A squad's vault in progress, for the client's hop.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VaultState {
    pub from: (f32, f32),
    pub to: (f32, f32),
    /// Squad centre's share of the hop (0..1).
    pub progress: f32,
}

/// One explicit vault order still walking up to its wall.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PendingVault {
    pub approach: (f32, f32),
    pub land: (f32, f32),
}

/// A wall segment a squad can vault: a finished sandbag wall.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Wall {
    pub(crate) id: u32,
    pub(crate) x: f32,
    pub(crate) z: f32,
    /// Unit tangent and normal.
    t: (f32, f32),
    pub(crate) n: (f32, f32),
    half_len: f32,
    half_depth: f32,
}

impl Wall {
    fn local(&self, x: f32, z: f32) -> (f32, f32) {
        let (ox, oz) = (x - self.x, z - self.z);
        (ox * self.t.0 + oz * self.t.1, ox * self.n.0 + oz * self.n.1)
    }

    fn world(&self, along: f32, side: f32) -> (f32, f32) {
        (
            self.x + self.t.0 * along + self.n.0 * side,
            self.z + self.t.1 * along + self.n.1 * side,
        )
    }

    /// Where the segment `a -> b` crosses the wall's centre line, as a fraction of the
    /// segment, when it does within the wall's length.
    fn crossing(&self, a: (f32, f32), b: (f32, f32)) -> Option<f32> {
        let (aa, sa) = self.local(a.0, a.1);
        let (ab, sb) = self.local(b.0, b.1);
        // Starting on the wall (inside its depth) or ending on it is a seat, not a crossing.
        if sa.abs() <= self.half_depth || sb.abs() <= self.half_depth * 0.25 {
            return None;
        }
        if sa.signum() == sb.signum() {
            return None;
        }
        let k = sa / (sa - sb);
        let along = aa + (ab - aa) * k;
        (along.abs() <= self.half_len + 0.3).then_some(k)
    }
}

// =======================================================================================
// Lockstep state
// =======================================================================================

/// The terrain with every standing sandbag wall closed, for a squad that does not vault.
fn walled(nav: &crate::pathing::NavGrid, walls: &[Wall]) -> crate::pathing::NavGrid {
    let mut grid = nav.clone();
    let mut pieces = grid.foot_walls().to_vec();
    pieces.extend(walls.iter().map(|w| crate::pathing::FootWall {
        entity_id: u32::MAX - w.id,
        x: w.x,
        z: w.z,
        tangent_x: w.t.0,
        tangent_z: w.t.1,
        half_len: w.half_len,
        half_depth: w.half_depth,
        vaultable: false,
        breakable: false,
    }));
    grid.set_foot_walls(pieces);
    grid
}

/// A route on `grid` that crosses none of `walls`, when there is one.
fn clean_way(
    grid: &crate::pathing::NavGrid,
    walls: &[Wall],
    p: (f32, f32),
    goal: (f32, f32),
) -> Option<Vec<(f32, f32)>> {
    let path = grid.find_path_for(p.0, p.1, goal.0, goal.1, crate::NavAgent::Infantry);
    let mut from = p;
    let clean = !path.is_empty()
        && path.iter().all(|&to| {
            let ok = walls.iter().all(|w| w.crossing(from, to).is_none());
            from = to;
            ok
        });
    clean.then_some(path)
}

impl SimWorld {
    // -----------------------------------------------------------------------------------
    // BUG-105
    // -----------------------------------------------------------------------------------

    /// Whether `player_id` lets its infantry vault walls on their own (off by default).
    pub fn auto_vault(&self, player_id: PlayerId) -> bool {
        self.m55
            .auto_vault
            .get(&player_id)
            .copied()
            .unwrap_or(false)
    }

    /// [`crate::SimCommand::SetAutoVault`].
    pub fn set_auto_vault(&mut self, player_id: PlayerId, enabled: bool) {
        if enabled {
            self.m55.auto_vault.insert(player_id, true);
        } else {
            self.m55.auto_vault.remove(&player_id);
        }
        self.m60_sync_hops(player_id);
    }

    /// `squad_id`'s vault in progress.
    pub fn squad_vault_state(&self, squad_id: SquadId) -> Option<VaultState> {
        let (from, to, progress) = self.m21_vault(squad_id)?;
        Some(VaultState { from, to, progress })
    }

    /// How far soldier `model` of a squad that goes over a wall is with climbing it: 0 as he
    /// takes off [`CLIMB_REACH_M`] before it, a half on top, 1 when he is as far past it.
    /// 0 for a man who is at no wall, `None` when his squad goes over none.
    ///
    /// Milestone 85 (BUG-561): his own place says so. Retail sends a squad over in pairs, at
    /// 0, 0.5 and 0.75 s (`squad_vault_ext/timing_list`); ours played that by the clock, and
    /// men climbed thin air metres from the wall. In a marching wedge the pairs come to the
    /// wall about half a second apart by themselves.
    pub fn model_vault_progress(&self, squad_id: SquadId, model: usize) -> Option<f32> {
        if !self.m60.vault_pass.contains_key(&squad_id) && !self.is_vaulting(squad_id) {
            return None;
        }
        let sq = self.squads.get(&squad_id)?;
        let place = sq.slot_offsets.iter().take(sq.models as usize).nth(model);
        let (Some(o), Some(step)) = (place, sq.gait.steps.get(model)) else {
            return Some(0.0);
        };
        let len = step.0.phypot(step.1);
        if len < 0.05 {
            return Some(0.0);
        }
        let (x, z) = (sq.x + o.0, sq.z + o.1);
        let reach = (step.0 / len * CLIMB_REACH_M, step.1 / len * CLIMB_REACH_M);
        let (back, ahead) = ((x - reach.0, z - reach.1), (x + reach.0, z + reach.1));
        let map_wall = self
            .nav
            .vaultable_wall_crossed(back, ahead)
            .map(|(_, hit)| (hit.0 - back.0).phypot(hit.1 - back.1) / (2.0 * CLIMB_REACH_M));
        let bags = || {
            let walls = self.walls();
            let crossed = walls.iter().filter_map(|w| w.crossing(back, ahead));
            crossed.min_by(f32::total_cmp)
        };
        Some(
            map_wall
                .or_else(bags)
                .map_or(0.0, |k| (1.0 - k).clamp(0.0, 1.0)),
        )
    }

    /// Whether `squad_id` is going over a wall right now.
    pub fn is_vaulting(&self, squad_id: SquadId) -> bool {
        self.m21_vault(squad_id).is_some()
    }

    fn walls(&self) -> Vec<Wall> {
        self.field_defenses
            .iter()
            .filter(|d| {
                d.kind == FieldDefenseKind::Sandbags && !d.destroyed && d.build_progress >= 0.999
            })
            .map(|d| Wall {
                id: d.id,
                x: d.x,
                z: d.z,
                t: crate::protocol::defense_axis(d.yaw),
                n: crate::protocol::defense_normal(d.yaw),
                half_len: self.sandbag_half_len(d.id),
                half_depth: self.sandbag_half_depth(d.id),
            })
            .collect()
    }

    pub(crate) fn squad_can_vault(sq: &Squad) -> bool {
        sq.models > 0
            && sq.role.is_infantry()
            && !sq.role.is_team_weapon()
            && !matches!(
                sq.role,
                SquadRole::Mortar | SquadRole::MachineGun | SquadRole::AtGun
            )
            && sq.garrisoned_in.is_none()
            && sq.boarded_in.is_none()
    }

    /// [`crate::SimCommand::VaultBarrier`]: walk up to the wall nearest `(x, z)` on the
    /// squad's side and vault it, auto-vault or not.
    pub fn order_vault_barrier(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        x: f32,
        z: f32,
    ) -> bool {
        let Some(sq) = self.squads.get(&squad_id) else {
            return false;
        };
        if sq.owner != player_id
            || !Self::squad_can_vault(sq)
            || sq.retreating
            || self.is_vaulting(squad_id)
        {
            return false;
        }
        let (sx, sz, agent) = (sq.x, sq.z, sq.nav_agent());
        let Some(wall) = self
            .walls()
            .into_iter()
            .filter(|w| {
                let (a, s) = w.local(x, z);
                a.abs() <= w.half_len + VAULT_BARRIER_PICK_M
                    && s.abs() <= w.half_depth + VAULT_BARRIER_PICK_M
            })
            .min_by(|a, b| dist_sq(a.x, a.z, x, z).total_cmp(&dist_sq(b.x, b.z, x, z)))
        else {
            return false;
        };
        let (_, side) = wall.local(sx, sz);
        let side = if side.abs() < 1e-3 {
            1.0
        } else {
            side.signum()
        };
        let (click_along, _) = wall.local(x, z);
        let a = click_along.clamp(-wall.half_len + 0.4, wall.half_len - 0.4);
        let off = wall.half_depth + WALL_CLEARANCE_M;
        let approach = wall.world(a, side * off);
        let land = wall.world(a, -side * off);
        self.release_garrison_for_order(player_id, squad_id);
        self.m55_cancel_for_order(squad_id);
        self.m60.hop_trails.remove(&squad_id);
        let path = self
            .nav
            .find_path_for(sx, sz, approach.0, approach.1, agent);
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.order = crate::OrderKind::None;
            sq.capturing_point = None;
            sq.focus_target = None;
            sq.waypoints = if path.is_empty() {
                vec![approach]
            } else {
                path
            };
            sq.target_pos = sq.waypoints.first().copied();
        }
        self.m55
            .pending_vaults
            .insert(squad_id, PendingVault { approach, land });
        true
    }

    pub(crate) fn m55_step_pending_vaults(&mut self) {
        let ids: Vec<(SquadId, PendingVault)> = self
            .m55
            .pending_vaults
            .iter()
            .map(|(k, v)| (*k, *v))
            .collect();
        for (id, v) in ids {
            let Some(sq) = self.squads.get(&id) else {
                self.m55.pending_vaults.remove(&id);
                continue;
            };
            if sq.retreating || sq.models == 0 {
                self.m55.pending_vaults.remove(&id);
                continue;
            }
            let left = dist_sq(sq.x, sq.z, v.approach.0, v.approach.1).sqrt();
            let near = left <= 1.2;
            let idle = sq.waypoints.is_empty() && sq.target_pos.is_none();
            if left <= crate::cover::wall_hopping::CLIMB_LOOK_M {
                // Its point man comes to the wall before its middle does (BUG-561).
                let pass = crate::cover::wall_hopping::VAULT_PASS_TICKS;
                self.m60.vault_pass.insert(id, pass);
            }
            if !near && !idle {
                continue;
            }
            self.m55.pending_vaults.remove(&id);
            if dist_sq(sq.x, sq.z, v.approach.0, v.approach.1) > 3.0 * 3.0 {
                // Never got there (blocked): give up quietly.
                continue;
            }
            let from = (sq.x, sq.z);
            // BUG-452 (M79): an ordered vault into barbed wire is refused.
            if self.m79_vault_lands_in_wire(from, v.land) {
                continue;
            }
            self.m21_begin_vault(id, from, v.land, Vec::new());
        }
    }

    /// Moving infantry about to cross a sandbag wall either vaults it (the owner's
    /// auto-vault is on) or steps round its nearer end (off): never hops it by accident.
    pub(crate) fn m55_step_wall_crossings(&mut self) {
        let walls = self.walls();
        if walls.is_empty() {
            self.m55.detours.clear();
            return;
        }
        #[allow(
            clippy::type_complexity,
            reason = "local snapshot tuple, used only in this function"
        )]
        let movers: Vec<(SquadId, PlayerId, (f32, f32), (f32, f32))> = self
            .squads
            .values()
            .filter(|s| Self::squad_can_vault(s) && !self.m55.pending_vaults.contains_key(&s.id))
            .filter_map(|s| s.target_pos.map(|t| (s.id, s.owner, (s.x, s.z), t)))
            .collect();
        let mut seen = std::collections::BTreeSet::new();
        // Milestone 62 (BUG-184): the nav grid with every sandbag wall added as a wall
        // piece, built the first time a squad needs a way round one this tick.
        let mut walled_grid: Option<crate::pathing::NavGrid> = None;
        for (id, owner, p, t) in movers {
            if self.is_vaulting(id) {
                seen.insert(id);
                continue;
            }
            let (dx, dz) = (t.0 - p.0, t.1 - p.1);
            let d = (dx * dx + dz * dz).sqrt();
            if d < 0.05 {
                continue;
            }
            if self.auto_vault(owner)
                && let Some(sq) = self.squads.get(&id)
                && crate::movement::infantry_gait::way_ahead(sq, crate::cover::wall_hopping::CLIMB_LOOK_M)
                    .windows(2)
                    .any(|l| walls.iter().any(|w| w.crossing(l[0], l[1]).is_some()))
            {
                self.m60.vault_pass.insert(id, crate::cover::wall_hopping::VAULT_PASS_TICKS);
            }
            // A squad on its retreat makes no hop (but BUG-613's): it runs on over the bags.
            let runs = self.squads.get(&id).is_some_and(|s| s.retreating)
                && !self.m60.hops_home.contains(&id);
            if runs && self.auto_vault(owner) {
                continue;
            }
            let look = d.min(VAULT_LOOKAHEAD_M);
            let ahead = (p.0 + dx / d * look, p.1 + dz / d * look);
            let near = walls
                .iter()
                .filter(|w| w.crossing(p, ahead).is_some())
                .min_by(|a, b| dist_sq(a.x, a.z, p.0, p.1).total_cmp(&dist_sq(b.x, b.z, p.0, p.1)))
                .copied();
            let Some(wall) = near else {
                // Milestone 71 (BUG-313): a wall further down the route is planned round
                // now, once a second. Squads used to find it an arm's length away: on
                // Langres Grenadiers crawled 8 s through wire to the sandbags behind it and
                // crawled back out the same way.
                if (self.tick + u64::from(id)).is_multiple_of(u64::from(crate::SIM_TICK_HZ))
                    && !self.auto_vault(owner)
                {
                    let route = self
                        .squads
                        .get(&id)
                        .map(|s| s.waypoints.clone())
                        .unwrap_or_default();
                    let (mut from, mut gone) = (p, 0.0);
                    let hit = route.iter().any(|&to| {
                        let (a, len) = (from, dist_sq(from.0, from.1, to.0, to.1).sqrt());
                        let left = WALL_ROUTE_LOOK_M - gone;
                        (from, gone) = (to, gone + len);
                        let end = if len > left {
                            (
                                a.0 + (to.0 - a.0) * left / len,
                                a.1 + (to.1 - a.1) * left / len,
                            )
                        } else {
                            to
                        };
                        left > 0.0 && walls.iter().any(|w| w.crossing(a, end).is_some())
                    });
                    if hit && let Some(&goal) = route.last() {
                        let grid = walled_grid.get_or_insert_with(|| walled(&self.nav, &walls));
                        if let Some(path) = clean_way(grid, &walls, p, goal)
                            && let Some(sq) = self.squads.get_mut(&id)
                        {
                            sq.target_pos = path.first().copied();
                            sq.waypoints = path;
                        }
                    }
                }
                continue;
            };
            seen.insert(id);
            let (along, side) = wall.local(p.0, p.1);
            let side = side.signum();
            let off = wall.half_depth + WALL_CLEARANCE_M;
            let a = along.clamp(-wall.half_len + 0.2, wall.half_len - 0.2);
            let land = wall
                .crossing(p, ahead)
                .map(|k| (p.0 + (ahead.0 - p.0) * k, p.1 + (ahead.1 - p.1) * k))
                .and_then(|hit| self.m60_lands_ahead((p, t), hit, wall.t, off))
                .unwrap_or_else(|| wall.world(a, -side * off));
            let mut wps = self
                .squads
                .get(&id)
                .map(|s| s.waypoints.clone())
                .unwrap_or_default();
            if wps.is_empty() {
                wps.push(t);
            }
            let goal = wps.last().copied().unwrap_or(t);
            // BUG-452 (M79): never vault into barbed wire laid behind the bags. BUG-621: nor
            // where it only hops to and fro, nor while it is to walk round, if that gets it
            // where it is going.
            let hops = self.auto_vault(owner) && !self.m79_vault_lands_in_wire(p, land);
            let walks = hops && self.m60.vault_ban.contains_key(&id) && {
                let grid = walled_grid.get_or_insert_with(|| walled(&self.nav, &walls));
                clean_way(grid, &walls, p, goal)
                    .and_then(|way| way.last().copied())
                    .is_some_and(|end| dist_sq(end.0, end.1, goal.0, goal.1) <= 1.0)
            };
            if hops && !walks && !self.m60_hops_in_circles(id, p, goal) {
                // Milestone 85 (BUG-621): a point of its way that lies between two walls that
                // overlap is behind it once it has landed beyond both. It came back for the
                // point over the one, and set out again over the other.
                let back = (land.0 - t.0) * (t.0 - p.0) + (land.1 - t.1) * (t.1 - p.1) > 0.0
                    && walls.iter().any(|w| w.crossing(land, t).is_some());
                if back
                    && let Some(&next) = wps.get(1)
                    && self
                        .nav
                        .leg_clear_for(land, next, crate::NavAgent::InfantryVaulting)
                {
                    wps.remove(0);
                }
                self.m55.detours.remove(&id);
                self.m21_begin_vault(id, p, land, wps);
                continue;
            }
            if self.m55.detours.get(&id) == Some(&wall.id) {
                continue;
            }
            // Milestone 62 (BUG-184): plan the rest of the walk round every sandbag wall at
            // once. Stepping round one piece's end and then resuming the old route sent a
            // squad at a row of pieces (three bags round a victory point on Red Ball
            // Express) round the first end, back across the next piece, round that one's
            // end and back again, for as long as the order stood.
            let grid = walled_grid.get_or_insert_with(|| walled(&self.nav, &walls));
            if let Some(path) = clean_way(grid, &walls, p, goal) {
                if let Some(sq) = self.squads.get_mut(&id) {
                    sq.target_pos = path.first().copied();
                    sq.waypoints = path;
                }
                self.m55.detours.insert(id, wall.id);
                continue;
            }
            // No clean way round (the goal is fenced in): step round the nearer end, out to
            // the corner on this side, then past it on the far side, then on with the route.
            let end = if along >= 0.0 { 1.0 } else { -1.0 };
            let corner_along = end * (wall.half_len + WALL_CLEARANCE_M);
            let near_corner = wall.world(corner_along, side * off);
            let far_corner = wall.world(corner_along, -side * off);
            if let Some(sq) = self.squads.get_mut(&id) {
                let mut wps = vec![near_corner, far_corner];
                if sq.waypoints.is_empty() {
                    wps.push(t);
                } else {
                    wps.extend(sq.waypoints.iter().copied());
                }
                sq.waypoints = wps;
                sq.target_pos = Some(near_corner);
            }
            self.m55.detours.insert(id, wall.id);
        }
        self.m55.detours.retain(|id, _| seen.contains(id));
        // A detour stays noted while its squad still walks round that wall.
        let walking: Vec<SquadId> = self.m55.detours.keys().copied().collect();
        for id in walking {
            if self.squads.get(&id).is_none_or(|s| s.target_pos.is_none()) {
                self.m55.detours.remove(&id);
            }
        }
    }
}
