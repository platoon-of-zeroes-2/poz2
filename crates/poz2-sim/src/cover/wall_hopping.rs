//! Fences and walls stop infantry until they hop over.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use crate::{dist_sq, PlayerId, SimWorld, Squad, SquadId, TeamId};
use crate::construction::remembered_mines::RememberedMine;
use crate::cover::barrier_vaulting::{VAULT_LOOKAHEAD_M, WALL_CLEARANCE_M};
use crate::pathing::NavAgent;

// =======================================================================================
// BUG-165: fences and walls stop infantry
// =======================================================================================

/// Ticks a squad's men may still step over the vaultable wall their squad just vaulted
/// (4 s at 8 Hz: the retail vault takes 0.75 s, then the last pair walks up and follows).
pub const VAULT_PASS_TICKS: u32 = 32;
/// This far (m) along its route a squad looks for the wall it is going over: from there on its
/// men may climb it. The first of a marching wedge walk three metres ahead of its middle, and
/// stood at the wall until the middle had come up to it (BUG-561). Looking as far ahead as the
/// men do for a way through keeps them from drawing in as if the wall were shut.
pub(crate) const CLIMB_LOOK_M: f32 = crate::movement::infantry_gait::LOOK_AHEAD_M + 3.0;
/// Farthest (m) behind a wall that a squad lands straight on along its route.
const STRAIGHT_LANDING_M: f32 = 2.5;
/// Where there is no room so near, the longest hop (m) a squad makes to where there is.
const LANDING_REACH_M: f32 = 6.5;
/// Step (m) of the search for room behind a wall.
const LANDING_STEP_M: f32 = 0.5;
/// A squad that has another wall before it where it lands is at least this much (m) nearer to
/// where it is going.
const LANDING_GAIN_M: f32 = 0.5;
/// Where a squad comes down behind a wall, and its way on from there.
type Landing = ((f32, f32), Vec<(f32, f32)>);
/// Ticks a squad plans without hopping after a hop was refused (no room to land).
pub const VAULT_BAN_TICKS: u32 = 80;
/// A squad that takes off again this near (m) to where it took off before, on its way to the
/// same goal, hops in circles.
const SAME_START_M: f32 = 1.5;
/// Two goals this near (m) to each other are one.
const SAME_GOAL_M: f32 = 0.5;
/// The hops towards one goal a squad remembers.
const HOP_TRAIL_LEN: usize = 8;

/// Where a squad took off, hop by hop, on its way to one goal.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HopTrail {
    pub goal: (f32, f32),
    pub starts: Vec<(f32, f32)>,
}

/// A step longer than this in one tick is no walk (a squad leaving a house or a transport,
/// a walk-on arriving): the wall hold leaves it alone (m).
pub const WALL_HOLD_MAX_STEP_M: f32 = 2.5;

/// Where a squad on foot stood when the tick began: its centre, then each of its men.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FootStart {
    pub squad: SquadId,
    pub models: u32,
    pub centre: (f32, f32),
    pub men: Vec<(f32, f32)>,
}

/// Milestone 60 lockstep state.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct M60State {
    /// Every squad on foot at the start of this tick (the wall hold; never stored).
    #[serde(skip)]
    pub tick_start: Vec<FootStart>,
    /// Squads whose men may follow them over a vaultable wall, with the ticks left.
    #[serde(default)]
    pub vault_pass: BTreeMap<SquadId, u32>,
    /// Squads that plan round walls for now although their owner's Auto-Vault is on.
    #[serde(default)]
    pub vault_ban: BTreeMap<SquadId, u32>,
    /// BUG-613: squads on their retreat that no way on foot leads home from where they stand,
    /// only one over the walls round them.
    #[serde(default)]
    pub hops_home: BTreeSet<SquadId>,
    /// BUG-621: the hops each squad has made on the order it is on.
    #[serde(default)]
    pub hop_trails: BTreeMap<SquadId, HopTrail>,
    /// BUG-168: the house each flame squad is burning out and the tick of its last volley.
    #[serde(default)]
    pub flame_on_house: BTreeMap<SquadId, (u32, u64)>,
    /// Rounds of tank flamethrower bursts still to land.
    #[serde(default)]
    pub flame_rounds: Vec<crate::combat::flamethrowers::FlameRound>,
    /// BUG-169: enemy mines each team knows about, by team and field-defense id.
    #[serde(default)]
    pub remembered_enemy_mines: BTreeMap<TeamId, BTreeMap<u32, RememberedMine>>,
}

impl SimWorld {
    /// Start of the tick: note where every squad on foot and each of its men stand.
    pub(crate) fn m60_begin_tick(&mut self) {
        let mut start = std::mem::take(&mut self.m60.tick_start);
        start.clear();
        if !self.nav.foot_walls().is_empty() {
            for sq in self.squads.values() {
                if sq.role.is_vehicle()
                    || sq.models == 0
                    || sq.garrisoned_in.is_some()
                    || sq.boarded_in.is_some()
                {
                    continue;
                }
                start.push(FootStart {
                    squad: sq.id,
                    models: sq.models,
                    centre: (sq.x, sq.z),
                    men: sq
                        .slot_offsets
                        .iter()
                        .map(|o| (sq.x + o.0, sq.z + o.1))
                        .collect(),
                });
            }
        }
        self.m60.tick_start = start;
    }

    /// End of the tick.
    pub(crate) fn step_m60(&mut self) {
        self.m60_hold_at_walls();
        if !self.m60.flame_on_house.is_empty() {
            let (tick, squads) = (self.tick, &self.squads);
            let stale = crate::building_fire::flame_cycle_ticks() * 4;
            self.m60.flame_on_house.retain(|id, (_, last)| {
                squads.contains_key(id) && tick.saturating_sub(*last) <= stale
            });
        }
        self.m60_step_mine_memory();
    }

    /// BUG-165, the backstop. Movement and the formation already refuse every step through
    /// a wall piece, but a squad's centre is also shoved by other squads, pushed out of
    /// buildings and re-seated, and its men ride along with it. Whoever ended the tick on
    /// the far side of a piece he began it in front of is put back where he began. Men of
    /// a squad that just vaulted may be past a vaultable piece; a vaulting centre too.
    fn m60_hold_at_walls(&mut self) {
        let start = std::mem::take(&mut self.m60.tick_start);
        for s in &start {
            let hops = self.m60.vault_pass.contains_key(&s.squad) || self.is_vaulting(s.squad);
            let Some(sq) = self.squads.get_mut(&s.squad) else {
                continue;
            };
            if sq.garrisoned_in.is_some() || sq.boarded_in.is_some() || sq.models == 0 {
                continue;
            }
            // BUG-499: a squad that comes onto the map walks through the scenery along its
            // edge. A fence there held it for good, deaf to orders, its men wandering off.
            if self.m21.walk_ons.contains_key(&s.squad) {
                continue;
            }
            let nav = &self.nav;
            let walked = |a: (f32, f32), b: (f32, f32)| {
                let (dx, dz) = (b.0 - a.0, b.1 - a.1);
                dx * dx + dz * dz <= WALL_HOLD_MAX_STEP_M * WALL_HOLD_MAX_STEP_M
            };
            let before = (sq.x, sq.z);
            if walked(s.centre, before) && nav.foot_step_crosses_for(s.centre, before, hops) {
                sq.x = s.centre.0;
                sq.z = s.centre.1;
                // His men keep the ground they stand on.
                for o in &mut sq.slot_offsets {
                    *o = (before.0 + o.0 - sq.x, before.1 + o.1 - sq.z);
                }
            }
            // A casualty re-packs the slots: no man can be matched to where he stood.
            if sq.models != s.models || sq.slot_offsets.len() != s.men.len() {
                continue;
            }
            let c = (sq.x, sq.z);
            // The living: the place of a man who fell stays with the squad (BUG-488).
            let men = sq.models as usize;
            let climbs = &sq.slot_stuck_secs;
            let both = sq.slot_offsets.iter_mut().zip(s.men.iter());
            for (i, (o, &was)) in both.take(men).enumerate() {
                // ... and one who climbs out of a notch by himself (BUG-568).
                let hops = hops || climbs.get(i).is_some_and(|&t| t < 0.0);
                let now = (c.0 + o.0, c.1 + o.1);
                if walked(was, now) && nav.foot_step_crosses_for(was, now, hops) {
                    *o = (was.0 - c.0, was.1 - c.1);
                }
            }
        }
        self.m60.tick_start = start;
    }

    /// Once per tick, after the M55 vault steps and before movement.
    pub(crate) fn m60_step_before_movement(&mut self) {
        self.m60_step_wall_hops();
    }

    pub(crate) fn m60_hash_words(&self) -> Vec<u64> {
        let mut out = Vec::new();
        for (id, t) in &self.m60.vault_pass {
            out.push(u64::from(*id) | (u64::from(*t) << 32) | 0x60a0_0000_0000_0000);
        }
        for (id, t) in &self.m60.vault_ban {
            out.push(u64::from(*id) | (u64::from(*t) << 32) | 0x60b0_0000_0000_0000);
        }
        for id in &self.m60.hops_home {
            out.push(u64::from(*id) | 0x60e0_0000_0000_0000);
        }
        for (id, trail) in &self.m60.hop_trails {
            for p in std::iter::once(&trail.goal).chain(&trail.starts) {
                let at = u64::from(p.0.to_bits()) << 32 | u64::from(p.1.to_bits());
                out.push(at.rotate_left(id % 64) ^ 0x60f0_0000_0000_0000);
            }
        }
        for (id, (bid, tick)) in &self.m60.flame_on_house {
            out.push(
                u64::from(*id) ^ (u64::from(*bid) << 24) ^ (*tick << 40) ^ 0x60c0_0000_0000_0000,
            );
        }
        for r in &self.m60.flame_rounds {
            out.push(u64::from(r.squad_id) << 32 | u64::from(r.target_id));
            out.push(r.tick << 1 | u64::from(r.on_target));
            if let Some(hardpoint) = r.hardpoint {
                out.push(u64::from(hardpoint) ^ 0x6100_0000_0000_0000);
            }
        }
        for (team, mines) in &self.m60.remembered_enemy_mines {
            for (id, m) in mines {
                out.push(
                    u64::from(*id)
                        ^ (u64::from(*team) << 32)
                        ^ (m.seen_tick << 40)
                        ^ 0x60d0_0000_0000_0000,
                );
            }
        }
        out
    }

    /// Whether `squad_id`'s routes may cross vaultable map walls right now (its owner's
    /// Auto-Vault is on and it is a squad that can vault).
    pub fn squad_hops_walls(&self, squad_id: SquadId) -> bool {
        self.squads.get(&squad_id).is_some_and(|s| s.hops_walls)
    }

    /// What [`Squad::hops_walls`] of `sq` should be right now.
    pub(crate) fn m60_may_hop(&self, sq: &Squad) -> bool {
        !self.nav.foot_walls().is_empty()
            && Self::squad_can_vault(sq)
            && if sq.retreating {
                self.m60.hops_home.contains(&sq.id)
            } else {
                self.auto_vault(sq.owner)
            }
            && !self.m60.vault_ban.contains_key(&sq.id)
    }

    /// Milestone 85 (BUG-560): Auto-Vault switched on or off holds for the next order, in the
    /// same tick too.
    pub(crate) fn m60_sync_hops(&mut self, player_id: PlayerId) {
        let ids: Vec<(SquadId, bool)> = self
            .squads
            .values()
            .filter(|s| s.owner == player_id)
            .map(|s| (s.id, self.m60_may_hop(s)))
            .collect();
        for (id, hops) in ids {
            if let Some(sq) = self.squads.get_mut(&id) {
                sq.hops_walls = hops;
            }
        }
    }

    /// Whether a wall a man of `sq` can climb stands between him and its middle.
    fn m60_man_behind_wall(&self, sq: &Squad) -> bool {
        let mid = (sq.x, sq.z);
        let men = sq.slot_offsets.iter().take(sq.models as usize);
        men.map(|o| (mid.0 + o.0, mid.1 + o.1))
            .any(|at| self.nav.vaultable_wall_crossed(mid, at).is_some())
    }

    /// Whether a squad that goes over a wall from `p` can land at `at`.
    fn m60_has_room(&self, p: (f32, f32), at: (f32, f32)) -> bool {
        !self
            .nav
            .is_blocked_world_for(at.0, at.1, NavAgent::Infantry)
            && !self.nav.foot_wall_crossed_pad(p, at, true, 0.05)
            // BUG-452 (M79): no hop lands in barbed wire behind the wall.
            && !self.m79_vault_lands_in_wire(p, at)
    }

    /// Milestone 85 (BUG-561): a squad on the leg `p` to `t` meets the middle of a wall with
    /// the unit `tangent` at `hit` and lands straight on, once it is `over` metres past it, or
    /// at the end of a leg that ends right behind the wall, if the leg leads over the wall and
    /// not along it, and there is room. It landed straight across from the wall and swerved
    /// twice, and it ran past a place in cover behind the wall and stepped back to it.
    pub(crate) fn m60_lands_ahead(
        &self,
        (p, t): ((f32, f32), (f32, f32)),
        hit: (f32, f32),
        tangent: (f32, f32),
        over: f32,
    ) -> Option<(f32, f32)> {
        let left = dist_sq(hit.0, hit.1, t.0, t.1).sqrt();
        let dir = (
            (t.0 - hit.0) / left.max(1e-3),
            (t.1 - hit.1) / left.max(1e-3),
        );
        let slant = (dir.0 * tangent.1 - dir.1 * tangent.0).abs().max(0.01);
        let on = (over / slant).min(left);
        let at = (hit.0 + dir.0 * on, hit.1 + dir.1 * on);
        let over_it = on * slant >= 0.5 * over && on <= STRAIGHT_LANDING_M;
        (over_it && self.m60_has_room(p, at)).then_some(at)
    }

    /// Where a squad on the leg `p` to `t` that meets `wall` at `hit` comes down behind it:
    /// straight on, straight across, or else the nearest spot with room, on along the leg or
    /// to either side behind the wall.
    ///
    /// Milestone 85 (BUG-568): with only the first two of these, 249 hops in 60 AI matches
    /// were refused at the wall. A second fence stood a metre behind the first one, or a post
    /// at the very spot. The squad then walked round, and where a hop had brought it into a
    /// corner no walk leads out of, it pressed against the wall for ten seconds.
    ///
    /// `good`: the spots it goes on from.
    fn m60_landing(
        &self,
        (p, t): ((f32, f32), (f32, f32)),
        wall: &crate::pathing::FootWall,
        hit: (f32, f32),
        good: impl Fn((f32, f32)) -> bool,
    ) -> Option<(f32, f32)> {
        let (_, side) = wall.local(p.0, p.1);
        let (along, _) = wall.local(hit.0, hit.1);
        let over = wall.half_depth + WALL_CLEARANCE_M;
        let tangent = (wall.tangent_x, wall.tangent_z);
        let behind =
            |shift: f32, more: f32| wall.world(along + shift, -side.signum() * (over + more));
        if let Some(at) = self
            .m60_lands_ahead((p, t), hit, tangent, over)
            .filter(|&at| good(at))
            .or_else(|| Some(behind(0.0, 0.0)).filter(|&at| self.m60_has_room(p, at) && good(at)))
        {
            return Some(at);
        }
        let gap = |a: (f32, f32), b: (f32, f32)| (b.0 - a.0).phypot(b.1 - a.1);
        let left = gap(hit, t);
        let dir = (
            (t.0 - hit.0) / left.max(1e-3),
            (t.1 - hit.1) / left.max(1e-3),
        );
        let on = |d: f32| (hit.0 + dir.0 * d, hit.1 + dir.1 * d);
        let step = |k: i32| k as f32 * LANDING_STEP_M;
        let ahead = (1..=12).map(step).filter(|&d| d <= left).map(on);
        let beside = (-6..=6).flat_map(|s| (0..=6).map(move |m| behind(step(s), step(m))));
        let across = |at: &(f32, f32)| wall.local(at.0, at.1).1 * side < 0.0;
        ahead
            .chain(beside)
            .filter(|&at| gap(p, at) <= LANDING_REACH_M)
            .filter(across)
            .filter(|&at| self.m60_has_room(p, at) && good(at))
            .min_by(|&a, &b| (gap(p, a) + gap(a, t)).total_cmp(&(gap(p, b) + gap(b, t))))
    }

    /// Where a squad at `p`, on its `way` to `t` and beyond, comes down behind the `wall` it
    /// meets at `hit`, and its way on from there.
    ///
    /// Milestone 85 (BUG-605): it comes down where it can walk on to the next point of its way
    /// or has come nearer to it; or else beyond that one, and goes on to the one after it. In a
    /// corner between two walls, or where two of them cross, there is often no room, and a
    /// squad landed behind the second wall instead, was sent back over it, landed behind the
    /// first again, and hopped to and fro for the rest of the match: one squad in every second
    /// match on Red Ball Express.
    fn m60_hop(
        &self,
        (p, t): ((f32, f32), (f32, f32)),
        mut way: Vec<(f32, f32)>,
        wall: &crate::pathing::FootWall,
        hit: (f32, f32),
    ) -> Option<Landing> {
        let gap = |a: (f32, f32), b: (f32, f32)| (b.0 - a.0).phypot(b.1 - a.1);
        let nearer = |at: (f32, f32)| gap(at, t) + LANDING_GAIN_M < gap(p, t);
        let beyond = |at: (f32, f32)| (at.0 - t.0) * (t.0 - p.0) + (at.1 - t.1) * (t.1 - p.1) > 0.0;
        let walks_on = |at: (f32, f32)| self.nav.leg_clear_for(at, t, NavAgent::Infantry);
        let gets_on = |at| walks_on(at) || nearer(at) && !beyond(at);
        if let Some(at) = self.m60_landing((p, t), wall, hit, gets_on) {
            return Some((at, way));
        }
        if let Some(&next) = way.get(1) {
            let on = |at| self.nav.leg_clear_for(at, next, NavAgent::InfantryVaulting);
            if let Some(at) = self.m60_landing((p, t), wall, hit, on) {
                way.remove(0);
                return Some((at, way));
            }
        }
        Some((self.m60_landing((p, t), wall, hit, nearer)?, way))
    }

    /// `squad_id` is about to take off at `from` on its way to `goal`. Whether it hops in
    /// circles; it walks round the walls for a while then.
    ///
    /// Milestone 85 (BUG-621): where the ground leads a squad back over the wall it came from,
    /// whatever the reason, it hopped to and fro for as long as its order stood.
    pub(crate) fn m60_hops_in_circles(
        &mut self,
        squad_id: SquadId,
        from: (f32, f32),
        goal: (f32, f32),
    ) -> bool {
        let near = |a: (f32, f32), b: (f32, f32), r: f32| dist_sq(a.0, a.1, b.0, b.1) <= r * r;
        let trail = self.m60.hop_trails.entry(squad_id).or_default();
        if !near(trail.goal, goal, SAME_GOAL_M) {
            trail.goal = goal;
            trail.starts.clear();
        }
        let again = trail.starts.iter().any(|&s| near(s, from, SAME_START_M));
        if again {
            self.m60.hop_trails.remove(&squad_id);
            self.m60.vault_ban.insert(squad_id, VAULT_BAN_TICKS);
        } else {
            if trail.starts.len() == HOP_TRAIL_LEN {
                trail.starts.remove(0);
            }
            trail.starts.push(from);
        }
        again
    }

    /// BUG-165. Map fences and walls stop every soldier ([`crate::pathing::FootWall`]). A
    /// squad whose owner switched Auto-Vault on plans across the retail-vaultable ones
    /// ([`NavAgent::InfantryVaulting`]) and goes over each in a vault as it reaches it; its
    /// men follow for [`VAULT_PASS_TICKS`]. Nobody crosses a piece without `vaultable_ext`.
    fn m60_step_wall_hops(&mut self) {
        self.m60.vault_pass.retain(|_, t| {
            *t = t.saturating_sub(1);
            *t > 0
        });
        self.m60.vault_ban.retain(|_, t| {
            *t = t.saturating_sub(1);
            *t > 0
        });
        let squads = &self.squads;
        self.m60
            .hops_home
            .retain(|id| squads.get(id).is_some_and(|s| s.retreating && s.models > 0));
        self.m60.hop_trails.retain(|id, _| {
            let on_its_way = |s: &Squad| s.models > 0 && s.target_pos.is_some();
            squads.get(id).is_some_and(on_its_way)
        });
        // (squad, from, walk target)
        type Mover = (SquadId, (f32, f32), (f32, f32));
        let mut movers: Vec<Mover> = Vec::new();
        let ids: Vec<SquadId> = self.squads.keys().copied().collect();
        for id in ids {
            let vaulting = self.is_vaulting(id);
            if vaulting {
                self.m60.vault_pass.insert(id, VAULT_PASS_TICKS);
            }
            let Some(sq) = self.squads.get(&id) else {
                continue;
            };
            let hops = self.m60_may_hop(sq);
            // Nobody is left behind the wall his squad went over (BUG-561), whatever it does
            // next: one that was told to retreat, or that is to walk for a while because it
            // found no room for its next hop, left men on the fence for good (BUG-568).
            let climbs = Self::squad_can_vault(sq)
                && (self.auto_vault(sq.owner) || self.m60.hops_home.contains(&id));
            if climbs && self.m60.vault_pass.contains_key(&id) && self.m60_man_behind_wall(sq) {
                self.m60.vault_pass.insert(id, VAULT_PASS_TICKS);
            }
            if hops
                && !vaulting
                && !self.m55.pending_vaults.contains_key(&id)
                && let Some(t) = sq.target_pos
            {
                movers.push((id, (sq.x, sq.z), t));
                let way = crate::movement::infantry_gait::way_ahead(sq, CLIMB_LOOK_M);
                let over_a_wall =
                    |l: &[(f32, f32)]| self.nav.vaultable_wall_crossed(l[0], l[1]).is_some();
                if way.windows(2).any(over_a_wall) {
                    self.m60.vault_pass.insert(id, VAULT_PASS_TICKS);
                }
            }
            if sq.hops_walls != hops
                && let Some(sq) = self.squads.get_mut(&id)
            {
                sq.hops_walls = hops;
            }
        }
        for (id, p, t) in movers {
            let (dx, dz) = (t.0 - p.0, t.1 - p.1);
            let d = (dx * dx + dz * dz).sqrt();
            if d < 0.05 {
                continue;
            }
            let look = d.min(VAULT_LOOKAHEAD_M);
            let ahead = (p.0 + dx / d * look, p.1 + dz / d * look);
            let Some((wall, hit)) = self.nav.vaultable_wall_crossed(p, ahead) else {
                continue;
            };
            let way = self
                .squads
                .get(&id)
                .map(|s| s.waypoints.clone())
                .filter(|way| !way.is_empty())
                .unwrap_or_else(|| vec![t]);
            let goal = way.last().copied().unwrap_or(t);
            if let Some((land, wps)) = self.m60_hop((p, t), way, &wall, hit)
                && !self.m60_hops_in_circles(id, p, goal)
            {
                self.m21_begin_vault(id, p, land, wps);
                self.m60.vault_pass.insert(id, VAULT_PASS_TICKS);
                continue;
            }
            // No room to land past this piece, or it has been here before: walk round, and plan
            // round walls for a while.
            self.m60.vault_ban.insert(id, VAULT_BAN_TICKS);
            let Some(sq) = self.squads.get_mut(&id) else {
                continue;
            };
            sq.hops_walls = false;
            let goal = sq.waypoints.last().copied().unwrap_or(t);
            let path = self
                .nav
                .find_path_for(p.0, p.1, goal.0, goal.1, NavAgent::Infantry);
            if !path.is_empty() {
                sq.waypoints = path;
                sq.target_pos = sq.waypoints.first().copied();
            }
        }
    }
}
