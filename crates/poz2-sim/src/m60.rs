//! Milestone 60, Lane A: JD's playtest of pathing, orders, fire, mines and the AI
//! (BUG-165, 166, 168, 169, 170, 173, 174, 175, 177, 178).
//!
//! Live values read from `AttribArchive.sga`, patch 4.0.24336.0; see `docs/bug-log.md`.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::m55::{VAULT_LOOKAHEAD_M, WALL_CLEARANCE_M};
use crate::pathing::NavAgent;
use crate::{
    FieldDefense, FieldDefenseKind, PlayerId, SimWorld, Squad, SquadId, SquadRole, TeamId, dist_sq,
};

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
pub(crate) const CLIMB_LOOK_M: f32 = crate::m85_gait::LOOK_AHEAD_M + 3.0;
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
    /// BUG-169: enemy mines each team knows about, by team and field-defense id.
    #[serde(default)]
    pub remembered_enemy_mines: BTreeMap<TeamId, BTreeMap<u32, RememberedMine>>,
}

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

    /// BUG-168. Flame squad `attacker_id` just fired at the garrison of house `building_id`:
    /// the retail flame damage that lands on the house. The sim's flamethrowers fire far
    /// more often than the retail weapon (and a whole squad fires them), so the house is
    /// burned at the retail rate ([`crate::FLAME_HOUSE_DPS`]) for the time since this
    /// squad's last volley at it, one retail burst cycle at most.
    pub(crate) fn m60_flame_volley_on_house(
        &mut self,
        attacker_id: SquadId,
        building_id: u32,
    ) -> f32 {
        let tick = self.tick;
        let cycle = crate::building_fire::flame_cycle_ticks();
        let elapsed = match self.m60.flame_on_house.get(&attacker_id) {
            Some(&(bid, last)) if bid == building_id => tick.saturating_sub(last).min(cycle),
            _ => cycle,
        };
        self.m60
            .flame_on_house
            .insert(attacker_id, (building_id, tick));
        crate::FLAME_HOUSE_DPS * elapsed as f32 * crate::SIM_DT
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
        let gap = |a: (f32, f32), b: (f32, f32)| (b.0 - a.0).hypot(b.1 - a.1);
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
        let gap = |a: (f32, f32), b: (f32, f32)| (b.0 - a.0).hypot(b.1 - a.1);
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
                let way = crate::m85_gait::way_ahead(sq, CLIMB_LOOK_M);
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

// =======================================================================================
// BUG-173: a grenade thrown at a squad lands on a man
// =======================================================================================

/// A grenade aimed within this of an enemy soldier the thrower's team can see lands on
/// him (m). A retail squad's position is one of its members, so a grenade thrown "at the
/// squad" always lands among its men; the sim's squad position is the middle of a line
/// with 1.9 m between files, where nobody stands, and the rifle grenade's full-damage
/// band is 0.75 m (`grenadier_kar_98k_rifle_grenade_mp`: damage 80, radius 3, distance
/// 0.75 / 1.5 / 2.25, damage 1 / 0.75 / 0.25).
pub const GRENADE_AIM_SNAP_M: f32 = 1.6;

impl crate::Squad {
    /// Hold fire, or fire at will again.
    ///
    /// Milestone 85 (BUG-618): one that walks at somebody it met on an attack-move takes up its
    /// way again; it walked right up to him, silent, and went on from there.
    pub(crate) fn toggle_hold_fire(&mut self) {
        self.hold_fire = !self.hold_fire;
        let onward = matches!(self.order, crate::OrderKind::AttackMove { .. });
        if self.hold_fire && onward && !self.role.is_vehicle() {
            self.target_pos = None;
            self.waypoints.clear();
        }
    }
}

impl SimWorld {
    /// Where a grenade `squad_id` throws at `(x, z)` is really aimed: the nearest enemy
    /// soldier on foot within [`GRENADE_AIM_SNAP_M`] that the thrower's team sees, else the
    /// point itself.
    pub fn m60_grenade_aim(&self, squad_id: SquadId, x: f32, z: f32) -> (f32, f32) {
        let Some(team) = self.squads.get(&squad_id).map(|s| s.team) else {
            return (x, z);
        };
        let mut best: Option<(f32, (f32, f32))> = None;
        for s in self.squads.values() {
            if s.team == team
                || s.models == 0
                || s.role.is_vehicle()
                || s.garrisoned_in.is_some()
                || s.boarded_in.is_some()
            {
                continue;
            }
            if dist_sq(s.x, s.z, x, z) > 15.0 * 15.0 {
                continue;
            }
            for o in s.slot_offsets.iter().take(s.models as usize) {
                let man = (s.x + o.0, s.z + o.1);
                let d2 = dist_sq(man.0, man.1, x, z);
                if d2 <= GRENADE_AIM_SNAP_M * GRENADE_AIM_SNAP_M
                    && best.is_none_or(|b| d2 < b.0)
                    && self.is_point_revealed_to_team(team, man.0, man.1)
                {
                    best = Some((d2, man));
                }
            }
        }
        best.map_or((x, z), |b| b.1)
    }
}

// =======================================================================================
// BUG-166: order targets stay on the map
// =======================================================================================

/// Every ground coordinate and angle `cmd` carries is a finite number. The command gate
/// (`m21_sanitize_command`) drops an order with a NaN or infinite target, and pulls every
/// finite one [`crate::m21::COMMAND_CLAMP_INSET_M`] inside the playable rect: the same
/// rect the one-way border (BUG-104) keeps squads in.
pub fn command_points_finite(cmd: &crate::SimCommand) -> bool {
    use crate::SimCommand as C;
    use crate::protocol::QueuedOrder as Q;
    let ok = |vals: &[f32]| vals.iter().all(|v| v.is_finite());
    match cmd {
        C::Queued(inner) => command_points_finite(inner),
        C::Move { x, z, facing, .. } => ok(&[*x, *z]) && facing.is_none_or(f32::is_finite),
        C::BuildFieldDefense { x, z, yaw, .. } | C::BuildRetailConstruction { x, z, yaw, .. } => {
            ok(&[*x, *z, *yaw])
        }
        C::CallOffMapDirectional {
            x, z, heading_rad, ..
        } => ok(&[*x, *z, *heading_rad]),
        C::BuildStructure { x, z, .. }
        | C::AttackMove { x, z, .. }
        | C::AttackGround { x, z, .. }
        | C::ReverseMove { x, z, .. }
        | C::SetRallyPoint { x, z, .. }
        | C::SetBuildingRally { x, z, .. }
        | C::SetBuildingRallyPoint { x, z, .. }
        | C::ThrowSmoke { x, z, .. }
        | C::ThrowGrenade { x, z, .. }
        | C::ThrowAtGrenade { x, z, .. }
        | C::UseCommanderAbility { x, z, .. }
        | C::UseRetailCommanderAbility { x, z, .. }
        | C::Barrage { x, z, .. }
        | C::PlaceRadioBeacon { x, z, .. }
        | C::VaultCover { x, z, .. }
        | C::PlantTripwireFlare { x, z, .. }
        | C::FireBaseArtillery { x, z, .. }
        | C::TacticalPing { x, z, .. }
        | C::VaultBarrier { x, z, .. } => ok(&[*x, *z]),
        C::CreepingBarrage {
            start_x,
            start_z,
            end_x,
            end_z,
            ..
        }
        | C::UseDirectionalCommanderAbility {
            start_x,
            start_z,
            end_x,
            end_z,
            ..
        } => ok(&[*start_x, *start_z, *end_x, *end_z]),
        C::ActivateSquadAbility {
            target_x,
            target_z,
            end_x,
            end_z,
            ..
        } => {
            ok(&[*target_x, *target_z])
                && end_x.is_none_or(f32::is_finite)
                && end_z.is_none_or(f32::is_finite)
        }
        C::FaceGarrison { yaw, .. } => yaw.is_finite(),
        C::QueueOrder { order, .. } => match order {
            Q::Move { x, z, facing } => ok(&[*x, *z]) && facing.is_none_or(f32::is_finite),
            Q::AttackMove { x, z }
            | Q::ReverseMove { x, z }
            | Q::BuildFieldDefense { x, z, .. } => ok(&[*x, *z]),
            _ => true,
        },
        _ => true,
    }
}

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
            crate::m25_constructions::RETAIL_MINE_TRIGGER_M
        } else {
            LEGACY_MINE_TRIGGER_M
        }
    }

    /// Per tick: every team forgets mines that are gone and learns the enemy mines it
    /// watches being laid (unfinished or not yet armed, in its sight) or sweeps.
    fn m60_step_mine_memory(&mut self) {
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
                (dist <= radius).then(|| {
                    (
                        d.id,
                        max_dmg * (1.0 - (1.0 - MINE_BLAST_EDGE_FRAC) * dist / radius),
                    )
                })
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
                        && crate::m26::squad_can_attack_ground(s)
                })
                .filter(|s| {
                    !crate::m58::primary_holds_auto_fire(
                        s.role,
                        crate::m58::fire_rule(&s.retail_squad, &s.weapon),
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
        }
    }
}

// =======================================================================================
// BUG-175: every army's mainline squad throws its AT snare
// =======================================================================================

/// Whether `role` of `faction` carries the army's AT snare: Conscripts, Grenadiers,
/// Volksgrenadiers and Riflemen (line infantry), and the British Royal Engineers
/// (`sapper_heat_grenade_mp`; Infantry Sections have none without a commander).
pub fn snare_role(faction: crate::Faction, role: SquadRole) -> bool {
    match faction {
        crate::Faction::British => role == SquadRole::Pioneer,
        _ => role == SquadRole::LineInfantry,
    }
}

impl SimWorld {
    /// Whether `sq`'s retail card carries its army's snare: an AT grenade ability, or the
    /// army's snare by name (the Riflemen's `rifleman_at_rifle_grenade_vet` is filed with
    /// the rifle grenades). A squad without a retail card always does.
    pub(crate) fn m60_kit_carries_snare(&self, sq: &crate::Squad) -> bool {
        let Some(kit) = self.squad_kit(sq) else {
            return true;
        };
        if kit.has_archetype(crate::squad_kits::AbilityArchetype::AtGrenade) {
            return true;
        }
        let Some(p) = self.players.get(sq.owner as usize) else {
            return false;
        };
        let snare = crate::stats::retail_at_snare_for_squad(p.faction, &sq.retail_squad);
        kit.abilities
            .iter()
            .any(|a| a.stem.eq_ignore_ascii_case(snare.ability))
    }

    /// Munitions `player_id` pays for an AT snare (retail 25, less with the bulletin).
    pub(crate) fn m60_snare_cost(&self, player_id: PlayerId) -> f32 {
        let Some(p) = self.players.get(player_id as usize) else {
            return 0.0;
        };
        let base = match p.faction {
            crate::Faction::Soviet => self.stats.soviet_at_grenade.cost_mun,
            crate::Faction::Wehrmacht | crate::Faction::Okw => {
                self.stats.german_panzerfaust.cost_mun
            }
            f => crate::stats::retail_at_snare_for_squad(f, "").cost_mun,
        };
        let ability = crate::stats::retail_at_snare_for_squad(p.faction, "").ability;
        let base = base
            * self.bulletin_target_mult(
                player_id,
                ability,
                crate::BulletinStat::AbilityMunitionCost,
            );
        if self.has_bulletin(player_id, crate::IntelBulletinId::GrenadeMunitions) {
            base * 0.85
        } else {
            base
        }
    }

    /// Whether `player_id` has what its army's snare needs: the Conscript grenade package
    /// (Soviet), nothing (Wehrmacht, OKW: their HQ stands from the start), a Lieutenant or
    /// Captain (US Forces Riflemen) or the Platoon Command Post (Royal Engineers, retail
    /// `required_entity british_building_1_mp`).
    pub(crate) fn m60_snare_unlocked(&self, player_id: PlayerId) -> bool {
        let Some(p) = self.players.get(player_id as usize) else {
            return false;
        };
        let built = |kinds: &[crate::BuildingKind]| {
            self.buildings.iter().any(|b| {
                b.owner == player_id && b.hp > 0.0 && b.is_complete() && kinds.contains(&b.kind)
            })
        };
        match p.faction {
            crate::Faction::UsForces => built(&[
                crate::BuildingKind::Barracks,
                crate::BuildingKind::SupportDepot,
            ]),
            crate::Faction::British => built(&[crate::BuildingKind::Barracks]),
            _ => p.unlocked_at_grenade,
        }
    }
}

// =======================================================================================
// BUG-170: engagement distance by weapon type
// =======================================================================================

/// A close-range squad never stands closer than this to the men it attacks (m).
pub const CLOSE_RANGE_STANDOFF_MIN_M: f32 = 6.0;
/// ... nor further than this (m).
pub const CLOSE_RANGE_STANDOFF_MAX_M: f32 = 12.0;
/// A close-range squad stops this far outside its weapon's retail `range/near` (m), so
/// the whole formation, not only its front man, shoots inside the near band.
pub const CLOSE_RANGE_STANDOFF_PAD_M: f32 = 2.0;
/// An automatic weapon whose retail `range/mid` is at most this is a close-range weapon.
/// Live `4.0.24336.0`: MP40 8/15/35, Sten 8/15/35, Commando Sten 10/19/35, Sturmpionier
/// MP44 3/15/35, Panzergrenadier MP44 5/19/35, Shock Troops PPSh 10/17/35 all burst and sit
/// at 15-19;
/// the bolt and semi-automatic rifles (Mosin, Kar98k, Lee Enfield 8.75/25/35; Garand, SVT
/// 6/16/35; carbines 4/22/35) fire single shots.
pub const CLOSE_RANGE_WEAPON_MID_M: f32 = 20.0;
/// A portable flamethrower (retail range 7/12/20) is fought from this share of its far
/// range: 12 m, its mid band.
pub const FLAME_STANDOFF_FRAC: f32 = 0.6;

/// Whether `w` is a submachine gun or an assault rifle: a burst weapon with a short mid
/// band. Its accuracy at the far band is a fraction of its near accuracy (MP40 0.463 near,
/// 0.115 far), so a squad that stops at its 35 m far range barely hits.
pub fn weapon_is_close_range(w: &crate::WeaponStats) -> bool {
    !w.is_cannon
        && !w.is_mortar
        && w.rounds_per_burst > 1
        && w.range_far > 0.0
        && w.range_mid <= CLOSE_RANGE_WEAPON_MID_M
}

/// The distance a close-range foot squad closes to before it stands and shoots: 6-12 m.
/// `None` for squads that fight at long range (rifles, light machine guns), team weapons
/// and vehicles: those keep engaging from their weapon's far band (25-35 m).
///
/// A squad is close-range when it carries a portable flamethrower, when its main weapon
/// is a submachine gun or an assault rifle ([`weapon_is_close_range`]), or when at least
/// half its men carry such a weapon in their slots (Conscripts with PPSh).
pub fn close_range_standoff(sq: &crate::Squad) -> Option<f32> {
    if sq.role.is_vehicle() || sq.role.is_team_weapon() || sq.models == 0 {
        return None;
    }
    let clamp = |d: f32| d.clamp(CLOSE_RANGE_STANDOFF_MIN_M, CLOSE_RANGE_STANDOFF_MAX_M);
    if let Some(far) = crate::m56::flame_closing_range(sq) {
        return Some(clamp(far * FLAME_STANDOFF_FRAC));
    }
    if weapon_is_close_range(&sq.weapon) {
        return Some(clamp(sq.weapon.range_near + CLOSE_RANGE_STANDOFF_PAD_M));
    }
    let slots = || {
        sq.slot_weapons
            .iter()
            .filter(|s| weapon_is_close_range(&s.weapon))
    };
    let carriers: u32 = slots().map(|s| s.carriers).sum();
    if carriers > 0 && carriers * 2 >= sq.models {
        let near = slots()
            .map(|s| s.weapon.range_near)
            .fold(f32::INFINITY, f32::min);
        return Some(clamp(near + CLOSE_RANGE_STANDOFF_PAD_M));
    }
    None
}

/// What a close-range squad on an attack-move does about the enemy infantry in front of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum CloseQuarters {
    /// Enemy infantry stands inside its stand-off: stop and shoot.
    Hold,
    /// Enemy infantry is in sight but further than its stand-off: walk at it.
    Close { x: f32, z: f32 },
}

impl SimWorld {
    /// The stand-off a squad uses against `target`: its close-range distance against men
    /// on foot in the open, `None` (weapon range) against vehicles and garrisons.
    pub(crate) fn m60_standoff_against(
        &self,
        sq: &crate::Squad,
        target: &crate::Squad,
    ) -> Option<f32> {
        if target.role.is_vehicle() || target.garrisoned_in.is_some() {
            return None;
        }
        close_range_standoff(sq)
    }

    /// BUG-170: a close-range squad on an attack-move used to stop as soon as anything
    /// stood inside its weapon's 35 m far band, where a submachine gun hits one shot in
    /// nine. It now walks at the nearest enemy infantry it can see and stops inside its
    /// stand-off. `None` when no such infantry is near: the attack-move's old rule applies
    /// (vehicles, garrisons and squads beyond the far band).
    pub(crate) fn m60_close_quarters(&self, sq: &crate::Squad) -> Option<CloseQuarters> {
        if sq.hold_fire {
            return None;
        }
        let standoff = close_range_standoff(sq)?;
        let far = sq.vet_weapon_range_far().max(standoff);
        let (d2, e) = self
            .squads
            .values()
            .filter(|e| e.team != sq.team && e.models > 0 && !e.retreating)
            .filter(|e| !e.role.is_vehicle() && e.garrisoned_in.is_none())
            .map(|e| (dist_sq(sq.x, sq.z, e.x, e.z), e))
            .filter(|(d2, _)| *d2 <= far * far)
            .filter(|(_, e)| {
                self.is_squad_visible_to_team(e.id, sq.team)
                    && !self.line_blocked_by_smoke(sq.x, sq.z, e.x, e.z)
                    && !self.hedgerow_blocks_direct_fire(sq, e.x, e.z)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.id.cmp(&b.1.id)))?;
        Some(if d2 <= standoff * standoff {
            CloseQuarters::Hold
        } else {
            CloseQuarters::Close { x: e.x, z: e.z }
        })
    }
}
