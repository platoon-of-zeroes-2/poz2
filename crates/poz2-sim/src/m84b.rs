//! Milestone 84b (BUG-479, BUG-481): retreats that end at the base entrance, and the British
//! 25-pounder base barrage at its retail pace.
//!
//! * **Retreat (BUG-479).** A squad retreating to its own HQ ran for the HQ's centre: past
//!   (British: through) the weapon racks in the front yard and on to the wall. It now runs
//!   for a clear spot in the open yard in front of the base ([`SimWorld::base_muster_point`])
//!   and its retreat is over [`RETREAT_MUSTER_RADIUS_M`] from that spot, or once it is
//!   [`RETREAT_HQ_RIM_M`] from the HQ's own wall (a squad coming home round the back).
//! * **25-pounders (BUG-481).** Every round of a barrage used to leave the guns on the tick
//!   of the order. The order now drops red signal smoke on the target at once and each gun
//!   works through its own salvos, one shell per [`BASE_GUN_CYCLE_SECS`], each in the air
//!   for [`BASE_SHELL_FLIGHT_SECS`].

use serde::{Deserialize, Serialize};

use crate::m22::BaseShellKind;
use crate::m49::ArtilleryArc;
use crate::*;

// ---------------------------------------------------------------------------------------
// BUG-479: the base entrance
// ---------------------------------------------------------------------------------------

/// A retreat home is over this close to the squad's muster spot (m).
pub const RETREAT_MUSTER_RADIUS_M: f32 = 5.0;
/// A retreat home is over this close to the HQ's own wall, from any side (m).
pub const RETREAT_HQ_RIM_M: f32 = 6.0;
/// Clear ground between a muster spot and a structure or weapon rack (m).
const MUSTER_CLEARANCE_M: f32 = 2.5;
/// How far in front of the HQ's centre the muster spots start (m), with no rack in front.
const MUSTER_FORWARD_M: f32 = 9.5;
/// Side offsets (m) of the muster spots, nearest the HQ's axis first, and the further rows
/// tried when the first is built over.
const MUSTER_SIDES_M: [f32; 5] = [0.0, 4.0, -4.0, 8.0, -8.0];
const MUSTER_ROWS_M: [f32; 3] = [0.0, 2.5, 5.0];
/// A spot another own squad stands on or runs for is left to it when a free one exists (m).
const MUSTER_SPACING_M: f32 = 3.0;

/// A way that ends this near the middle of the base (m) leads home: the headquarters itself is
/// solid, and a route to it ends at the nearest open cell.
const HOME_REACHED_M: f32 = 24.0;

/// Whether `path` ends within `reach` of `goal`.
fn gets_there(path: &[(f32, f32)], goal: (f32, f32), reach: f32) -> bool {
    path.last()
        .is_some_and(|end| dist_sq(end.0, end.1, goal.0, goal.1) <= reach * reach)
}

impl SimWorld {
    /// BUG-479: the open spot in front of `player_id`'s HQ, on the enemy side of any weapon
    /// rack, that a squad `squad_id` retreating home runs for. `None` without an HQ or with
    /// no clear ground there.
    pub fn base_muster_point(&self, player_id: PlayerId, squad_id: SquadId) -> Option<(f32, f32)> {
        let hq = self
            .buildings
            .iter()
            .find(|b| b.owner == player_id && b.kind == BuildingKind::Hq)?;
        let (fx, fz) = (hq.yaw.sin(), hq.yaw.cos());
        let (rx, rz) = (fz, -fx);
        // Weapon racks are no obstacle to the nav grid: keep off their footprints here.
        let racks: Vec<(f32, f32, f32)> = self
            .base_modules
            .iter()
            .filter(|m| m.kind.building().is_none())
            .map(|m| (m.x, m.z, crate::m82::british_module_radius(m.kind)))
            .collect();
        // The first row lies past every rack that stands before this HQ.
        let first = racks
            .iter()
            .filter_map(|&(x, z, r)| {
                let (dx, dz) = (x - hq.x, z - hq.z);
                let (side, fwd) = (dx * rx + dz * rz, dx * fx + dz * fz);
                let before = side.abs() < building_obstacle_radius(BuildingKind::Hq) + r;
                (before && (0.0..20.0).contains(&fwd)).then_some(fwd + r + MUSTER_CLEARANCE_M)
            })
            .fold(MUSTER_FORWARD_M, f32::max);
        let mut discs = self.structure_footprints();
        discs.extend(racks);
        let (half_w, half_h) = (self.playable_width * 0.49, self.playable_height * 0.49);
        let clear = |x: f32, z: f32| {
            x.abs() <= half_w
                && z.abs() <= half_h
                && !motion_blocked(&self.nav, &discs, x, z, MUSTER_CLEARANCE_M, NavAgent::Infantry)
        };
        let taken = |x: f32, z: f32| {
            let near = |p: (f32, f32)| dist_sq(x, z, p.0, p.1) < MUSTER_SPACING_M * MUSTER_SPACING_M;
            self.m84.musters.iter().any(|(id, &p)| *id != squad_id && near(p))
                || self.squads.values().any(|s| {
                    s.owner == player_id
                        && s.id != squad_id
                        && s.models > 0
                        && s.target_pos.is_none()
                        && near((s.x, s.z))
                })
        };
        let spots: Vec<(f32, f32)> = MUSTER_ROWS_M
            .into_iter()
            .flat_map(|row| MUSTER_SIDES_M.into_iter().map(move |side| (side, first + row)))
            .map(|(side, fwd)| (hq.x + rx * side + fx * fwd, hq.z + rz * side + fz * fwd))
            .filter(|&(x, z)| clear(x, z))
            .collect();
        spots
            .iter()
            .copied()
            .find(|&(x, z)| !taken(x, z))
            .or_else(|| spots.first().copied())
    }

    /// Route `squad_id`'s retreat from `(sx, sz)` to `home` (its
    /// [`Self::retreat_destination`]): the spot it runs for and the path. Only a retreat to
    /// the player's own HQ musters in the yard; rally points, the Major, a Forward Assembly
    /// and the Battlegroup HQ are run for as before.
    pub(crate) fn m84_retreat_route(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        (sx, sz): (f32, f32),
        home: (f32, f32),
    ) -> ((f32, f32), Vec<(f32, f32)>) {
        self.m84.musters.remove(&squad_id);
        let own_hq = self
            .players
            .get(player_id as usize)
            .is_some_and(|p| (p.hq_x, p.hq_z) == home);
        if own_hq && let Some(spot) = self.base_muster_point(player_id, squad_id) {
            let path = self.nav.find_path_for(sx, sz, spot.0, spot.1, false);
            // A path that stops short means the yard is cut off from here: run for the HQ.
            if self.walks_there((sx, sz), &path, spot, RETREAT_MUSTER_RADIUS_M) {
                self.m84.musters.insert(squad_id, spot);
                return (spot, path);
            }
        }
        let path = self.nav.find_path_for(sx, sz, home.0, home.1, false);
        if self.walks_there((sx, sz), &path, home, HOME_REACHED_M) {
            return (home, path);
        }
        // BUG-613 (M85): a yard fenced all round, and it came in over the fence. Its retreat
        // ended at the fence, as if it were home. It goes out the way it came.
        let climbs = self
            .squads
            .get(&squad_id)
            .is_some_and(Self::squad_can_vault);
        if !climbs {
            return (home, path);
        }
        let over = |to: (f32, f32)| {
            self.nav
                .find_path_for(sx, sz, to.0, to.1, NavAgent::InfantryVaulting)
        };
        let yard = self
            .base_muster_point(player_id, squad_id)
            .filter(|_| own_hq);
        let way = yard
            .map(|spot| (spot, over(spot)))
            .filter(|(spot, way)| gets_there(way, *spot, RETREAT_MUSTER_RADIUS_M));
        if let Some((spot, way)) = way {
            self.m84.musters.insert(squad_id, spot);
            self.hop_home(squad_id);
            return (spot, way);
        }
        let way = over(home);
        if gets_there(&way, home, HOME_REACHED_M) {
            self.hop_home(squad_id);
            return (home, way);
        }
        (home, path)
    }

    /// Whether `path` from `from` ends within `reach` of `goal` on foot. In a yard of a few
    /// metres the planner leads straight at the goal, through the fence (BUG-613).
    fn walks_there(
        &self,
        from: (f32, f32),
        path: &[(f32, f32)],
        goal: (f32, f32),
        reach: f32,
    ) -> bool {
        let shut_in = || {
            self.nav
                .pocket_exit(from.0, from.1, NavAgent::Infantry)
                .is_some()
        };
        gets_there(path, goal, reach) && !(path.len() == 1 && shut_in())
    }

    /// `squad_id` goes home over the walls, also when it was to walk round them for a while
    /// after a hop it found no room for.
    fn hop_home(&mut self, squad_id: SquadId) {
        self.m60.hops_home.insert(squad_id);
        self.m60.vault_ban.remove(&squad_id);
    }

    /// End the retreat of every squad that has reached the yard of its own HQ.
    pub(crate) fn m84_step_retreat_arrivals(&mut self) {
        if self.m84.musters.is_empty() {
            return;
        }
        let squads = &self.squads;
        self.m84
            .musters
            .retain(|id, _| squads.get(id).is_some_and(|s| s.retreating && s.models > 0));
        let home: Vec<SquadId> = self
            .m84
            .musters
            .iter()
            .filter(|&(id, &(mx, mz))| {
                let s = &self.squads[id];
                let rim = building_obstacle_radius(BuildingKind::Hq) + RETREAT_HQ_RIM_M;
                dist_sq(s.x, s.z, mx, mz) <= RETREAT_MUSTER_RADIUS_M * RETREAT_MUSTER_RADIUS_M
                    || self
                        .players
                        .get(s.owner as usize)
                        .is_some_and(|p| dist_sq(s.x, s.z, p.hq_x, p.hq_z) <= rim * rim)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in home {
            self.m84.musters.remove(&id);
            if let Some(sq) = self.squads.get_mut(&id) {
                sq.waypoints.clear();
                arrive_squad(sq);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// BUG-481: the 25-pounder base barrage
// ---------------------------------------------------------------------------------------

/// Seconds between the order (and its red signal smoke) and the first gun's first shell:
/// the shell weapon's `aim_time` 0.125 + `fire/wind_up` 0.7.
pub const BASE_GUN_LAY_SECS: f32 = 0.825;
/// Seconds between two shells of one gun. Retail reloads after every round: 4.7 s on the
/// Platoon Post's gun, 4.0 s on the Company Post's; one figure for both keeps the two guns
/// firing in turn, a shell every 2.2 s from a base with both posts.
pub const BASE_GUN_CYCLE_SECS: f32 = 4.4;
/// Least time between two shells of a barrage, however many guns answer (s; sim choice).
pub const BASE_GUN_MIN_INTERVAL_SECS: f32 = 1.5;
/// Seconds a 25-pounder shell is in the air, shortest and longest (sim choice: the retail
/// arc below gives 2.6 to 4.1 s over 100 to 250 m).
pub const BASE_SHELL_FLIGHT_SECS: (f32, f32) = (3.5, 4.5);
/// Retail `british_88mm_he_artillery_base_mp`.
const BASE_SHELL_ARC: ArtilleryArc = ArtilleryArc {
    speed: 40.0,
    gravity: 30.0,
    speed_per_m: 0.1,
    speed_increment: 0.5,
    high_angle: false,
};
/// Seconds between two of Anvil's off-map airbursts, shortest and longest (retail 3 to 10).
const ANVIL_AIRBURST_GAP_SECS: (f32, f32) = (3.0, 10.0);

/// Seconds a base 25-pounder shell flies to a target `dist` m away.
pub fn base_shell_flight_secs(dist: f32) -> f32 {
    BASE_SHELL_ARC
        .flight_secs(dist)
        .clamp(BASE_SHELL_FLIGHT_SECS.0, BASE_SHELL_FLIGHT_SECS.1)
}

/// What fires a barrage round.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BaseRoundSource {
    /// The gun of this command post.
    Post(BuildingId),
    /// A commander's 25-pounder howitzer.
    Howitzer(SquadId),
    /// Anvil's off-map battery.
    OffMap,
}

/// A barrage round not fired yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BaseRound {
    /// Seconds until its gun fires it.
    pub secs: f32,
    pub source: BaseRoundSource,
    pub owner: PlayerId,
    pub team: TeamId,
    /// Muzzle.
    pub from: (f32, f32),
    /// Where it lands, scatter included.
    pub target: (f32, f32),
    pub radius: f32,
    pub damage: f32,
}

/// Red signal smoke burning on a 25-pounder target (retail `brit_smoke_marker_*`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignalSmoke {
    pub id: u32,
    pub owner: PlayerId,
    pub x: f32,
    pub z: f32,
    /// Seconds left: it burns until the barrage's last shell has landed.
    pub secs_left: f32,
}

/// How far from the red smoke the shells it calls can hurt (m): the 12 m they scatter over
/// and their blast.
pub const SIGNAL_SMOKE_ZONE_M: f32 = 16.0;

/// One gun (or battery) answering a call: `(source, muzzle, rounds)`.
type Battery = (BaseRoundSource, (f32, f32), u32);

/// When each round of `batteries` is fired: `(battery index, seconds after the order)`. The
/// guns fire in turn, the one with the most rounds first.
fn barrage_schedule(batteries: &[Battery]) -> Vec<(usize, f32)> {
    let n = batteries.len() as f32;
    let cycle = BASE_GUN_CYCLE_SECS.max(BASE_GUN_MIN_INTERVAL_SECS * n);
    let mut order: Vec<usize> = (0..batteries.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(batteries[i].2));
    let mut out: Vec<(usize, f32)> = Vec::new();
    for (turn, &i) in order.iter().enumerate() {
        out.extend(
            (0..batteries[i].2).map(|k| (i, BASE_GUN_LAY_SECS + cycle * (k as f32 + turn as f32 / n))),
        );
    }
    out.sort_by(|a, b| a.1.total_cmp(&b.1));
    out
}

impl SimWorld {
    /// Red signal smoke burning on 25-pounder targets.
    pub fn signal_smokes(&self) -> &[SignalSmoke] {
        &self.m84.signal_smokes
    }

    /// Barrage rounds `player_id`'s guns have still to fire.
    pub fn base_rounds_waiting(&self, player_id: PlayerId) -> usize {
        self.m84.base_rounds.iter().filter(|r| r.owner == player_id).count()
    }

    /// The guns that answer `player_id`'s high-explosive call, each with its own salvos.
    fn m84_he_batteries(&self, player_id: PlayerId) -> Vec<Battery> {
        let posts = self
            .british_base_guns(player_id)
            .into_iter()
            .map(|g| (BaseRoundSource::Post(g.building_id), (g.x, g.z), g.salvos));
        let howitzers = self
            .squads
            .values()
            .filter(|s| s.owner == player_id && s.models > 0 && crate::m56::is_commander_25_pounder(s))
            .map(|s| (BaseRoundSource::Howitzer(s.id), (s.x, s.z), crate::m56::BRITISH_HE_SALVOS));
        posts.chain(howitzers).collect()
    }

    /// A point uniformly spread over the disc of `radius` m round `(x, z)`.
    fn m84_scatter(&mut self, (x, z): (f32, f32), radius: f32) -> (f32, f32) {
        let r = radius * self.next_rand_f32().sqrt();
        let a = self.next_rand_f32() * std::f32::consts::TAU;
        (x + r * a.sin(), z + r * a.cos())
    }

    /// Red smoke on `target` now, and the rounds of a paid 25-pounder call queued on their
    /// guns. `salvos` caps the call (counter-battery: 4 rounds from the posts); `None` fires
    /// every gun's own salvos plus `airbursts` of Anvil's.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn m84_call_barrage(
        &mut self,
        owner: PlayerId,
        team: TeamId,
        target: (f32, f32),
        salvos: Option<u32>,
        scatter_m: f32,
        radius: f32,
        damage: f32,
        airbursts: u32,
    ) {
        let hq = self
            .players
            .get(owner as usize)
            .map_or(target, |p| (p.hq_x, p.hq_z));
        let batteries: Vec<Battery> = match salvos {
            None => self.m84_he_batteries(owner),
            Some(total) => {
                let guns = self.british_base_guns(owner);
                let n = guns.len() as u32;
                guns.into_iter()
                    .zip(0u32..)
                    .map(|(g, i)| {
                        let share = total / n + u32::from(i < total % n);
                        (BaseRoundSource::Post(g.building_id), (g.x, g.z), share)
                    })
                    .collect()
            }
        };
        let mut last = 0.0f32;
        for (i, secs) in barrage_schedule(&batteries) {
            let (source, from, _) = batteries[i];
            let at = self.m84_scatter(target, scatter_m);
            last = last.max(secs);
            self.m84.base_rounds.push(BaseRound {
                secs,
                source,
                owner,
                team,
                from,
                target: at,
                radius,
                damage,
            });
        }
        let mut secs = 0.0;
        for _ in 0..airbursts {
            let (lo, hi) = ANVIL_AIRBURST_GAP_SECS;
            secs += lo + (hi - lo) * self.next_rand_f32();
            let at = self.m84_scatter(target, crate::m56::BRITISH_ANVIL_AIRBURST_SPREAD_RADIUS_M);
            last = last.max(secs);
            self.m84.base_rounds.push(BaseRound {
                secs,
                source: BaseRoundSource::OffMap,
                owner,
                team,
                from: hq,
                target: at,
                radius: crate::m56::BRITISH_ANVIL_AIRBURST_BLAST_M,
                damage,
            });
        }
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        self.m84.signal_smokes.push(SignalSmoke {
            id,
            owner,
            x: target.0,
            z: target.1,
            secs_left: last + BASE_SHELL_FLIGHT_SECS.1,
        });
    }

    /// Fire the barrage rounds that are due and burn the signal smoke down. A round whose
    /// gun is gone (its post wrecked, its crew dead) is lost.
    pub(crate) fn m84_step_barrages(&mut self) {
        for s in &mut self.m84.signal_smokes {
            s.secs_left -= SIM_DT;
        }
        self.m84.signal_smokes.retain(|s| s.secs_left > 0.0);
        if self.m84.base_rounds.is_empty() {
            return;
        }
        let mut due = Vec::new();
        self.m84.base_rounds.retain_mut(|r| {
            r.secs -= SIM_DT;
            let fire = r.secs <= 0.0;
            if fire {
                due.push(r.clone());
            }
            !fire
        });
        for r in due {
            let stands = match r.source {
                BaseRoundSource::Post(id) => self
                    .buildings
                    .iter()
                    .any(|b| b.id == id && b.hp > 0.0 && b.is_complete()),
                BaseRoundSource::Howitzer(id) => {
                    self.squads.get(&id).is_some_and(|s| s.models > 0 && s.owner == r.owner)
                }
                BaseRoundSource::OffMap => true,
            };
            if !stands {
                continue;
            }
            let id = self.next_fx_id;
            self.next_fx_id += 1;
            let kind = if r.source == BaseRoundSource::OffMap {
                BaseShellKind::Airburst
            } else {
                BaseShellKind::Gun
            };
            self.m22.base_shells.insert(id, kind);
            let fuse = base_shell_flight_secs(dist_sq(r.from.0, r.from.1, r.target.0, r.target.1).sqrt());
            self.grenades.push(ActiveGrenade {
                id,
                owner_team: r.team,
                start_x: r.from.0,
                start_z: r.from.1,
                target_x: r.target.0,
                target_z: r.target.1,
                fuse_total: fuse,
                fuse_remaining: fuse,
                payload: GrenadePayload::Shell {
                    radius_dm: (r.radius * 10.0).round() as u16,
                    damage: r.damage.round() as u16,
                },
                source_player: r.owner,
                source_name: "25-Pounder Howitzer".to_string(),
                source_role: SquadRole::Mortar,
                source_mortar: true,
                source_squad: None,
            });
        }
    }

    /// Milestone 84b state hash.
    pub(crate) fn m84b_hash(&self, h: &mut u64) {
        let mut mix = |v: u64| crate::m44::mix_u64(h, v);
        let bits = |a: f32, b: f32| u64::from(a.to_bits()) | (u64::from(b.to_bits()) << 32);
        for (id, p) in &self.m84.musters {
            mix(u64::from(*id));
            mix(bits(p.0, p.1));
        }
        for r in &self.m84.base_rounds {
            mix(bits(r.secs, r.radius));
            mix(bits(r.target.0, r.target.1));
            mix(bits(r.from.0, r.from.1));
        }
        for s in &self.m84.signal_smokes {
            mix(u64::from(s.id));
            mix(bits(s.x, s.z));
            mix(u64::from(s.secs_left.to_bits()));
        }
    }
}
