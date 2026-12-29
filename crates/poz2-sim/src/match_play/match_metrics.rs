//! Milestone 85: read-only probes over a running match, so movement and AI changes are
//! judged by numbers instead of by eye.
//!
//! [`FlowProbe`] follows every soldier on foot and counts what a player sees as jerky
//! walking: turning on the spot, jumps in speed, one-tick stops in mid-walk, men shuffling
//! while their squad stands. [`BattleProbe`] follows every player's squads and counts how
//! well they are fought: squads and vehicles lost, vehicles saved, time fought in cover,
//! blasts taken, guns pointing the wrong way, tech times and banked resources.
//!
//! Neither probe writes to the world. Call `on_tick` once after each [`SimWorld::step`].

use poz2_map::portable_math::PortableMath;
use std::collections::{BTreeMap, VecDeque};

use crate::{
    BuildingKind, CoverLevel, Faction, PlayerId, SIM_DT, SIM_TICK_HZ, SimWorld, Squad, SquadId,
    SquadRole, SquadUpgrade, dist_sq, wrap_angle,
};

// ---- infantry movement ----------------------------------------------------------------------

/// A step this share of a stride or longer counts as walking.
const WALK_SHARE: f32 = 0.25;
/// A step under this share of a stride counts as standing.
const STAND_SHARE: f32 = 0.10;
/// A man turning by more than this between two walking ticks has turned back on himself.
pub const REVERSAL_RAD: f32 = 1.92; // 110 degrees
/// A turn sharper than this, but short of a reversal, is a swerve.
pub const SWERVE_RAD: f32 = 1.05; // 60 degrees
/// A change of walking speed by more than this share of a stride in one tick is a surge.
pub const SURGE_SHARE: f32 = 0.6;
/// Faster than this many strides a tick is a sprint nobody ordered.
pub const SPIKE_SHARE: f32 = 1.5;
/// A stop of at most this many ticks between two walks is a micro-halt.
const MICRO_HALT_TICKS: u16 = 6;
/// Window for a man pacing to and fro (ticks).
const PACE_WINDOW: usize = 24;
/// Walked this far in the window ...
const PACE_PATH_M: f32 = 3.0;
/// ... and ended up nearer than this share of it: pacing.
const PACE_NET_SHARE: f32 = 0.3;
/// A squad with no errand for this long has settled.
const SETTLED_TICKS: u32 = 16;
/// A settled man stepping further than this in one tick shuffles (m).
const SHUFFLE_M: f32 = 0.08;
/// Two men of a settled squad nearer to each other than this stand in one another (m) ...
const STACKED_M: f32 = 0.4;
/// ... once they have for this long: until then one only walks past the other.
const STACKED_TICKS: u16 = 8;
/// A step longer than this is a warp, not a walk (m).
const WARP_M: f32 = 3.0;
/// A reinforcement turning up farther than this from his squad is lost (m).
const STRAY_M: f32 = 9.0;
/// A new goal within this many ticks explains a turn.
const ORDER_TICKS: u64 = 3;
/// Two goals further apart than this are different errands (m).
const GOAL_CHANGE_M: f32 = 1.0;
/// Errands: a goal this far from the last one is a new errand, and coming back this near
/// to the one before it is a change of mind (m).
const ERRAND_M: f32 = 6.0;
const ERRAND_BACK_M: f32 = 3.0;
/// Changing back within this long is a flip-flop (ticks).
const FLIP_TICKS: u64 = 5 * SIM_TICK_HZ as u64;

/// Counts of one [`FlowProbe`]; add them up over matches with [`FlowCounts::add`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FlowCounts {
    /// Man-ticks on foot in the field.
    pub man_ticks: u64,
    /// Man-ticks spent walking.
    pub walk_ticks: u64,
    /// Men turning back on themselves with no new order behind it, and with one.
    pub reversals: u64,
    pub reversals_ordered: u64,
    /// Sharp turns with no new order behind them.
    pub swerves: u64,
    /// Jumps in walking speed from one tick to the next.
    pub surges: u64,
    /// Ticks walked faster than [`SPIKE_SHARE`] strides.
    pub spikes: u64,
    /// Short stops in mid-walk.
    pub micro_halts: u64,
    /// Men pacing to and fro.
    pub pacing: u64,
    /// Man-ticks in squads that have settled.
    pub settled_ticks: u64,
    /// Settled men stepping about.
    pub shuffles: u64,
    /// Settled men standing in a squadmate.
    pub stacked: u64,
    /// Settled squads whose centre was pushed.
    pub pushes: u64,
    /// Steps over [`WARP_M`].
    pub warps: u64,
    /// Men who joined their squad farther than [`STRAY_M`] from its centre.
    pub strays: u64,
    /// The squad's centre itself turning back with no new order.
    pub centre_reversals: u64,
    /// Squad-ticks on foot, walking.
    pub centre_walk_ticks: u64,
    /// Errands given, and errands changed back within five seconds.
    pub errands: u64,
    pub flips: u64,
    /// Sum of squared speed changes of walking men (strides per tick), for the jerk score.
    pub jerk_sum: f64,
}

impl FlowCounts {
    pub fn add(&mut self, o: &FlowCounts) {
        self.man_ticks += o.man_ticks;
        self.walk_ticks += o.walk_ticks;
        self.reversals += o.reversals;
        self.reversals_ordered += o.reversals_ordered;
        self.swerves += o.swerves;
        self.surges += o.surges;
        self.spikes += o.spikes;
        self.micro_halts += o.micro_halts;
        self.pacing += o.pacing;
        self.settled_ticks += o.settled_ticks;
        self.shuffles += o.shuffles;
        self.stacked += o.stacked;
        self.pushes += o.pushes;
        self.warps += o.warps;
        self.strays += o.strays;
        self.centre_reversals += o.centre_reversals;
        self.centre_walk_ticks += o.centre_walk_ticks;
        self.errands += o.errands;
        self.flips += o.flips;
        self.jerk_sum += o.jerk_sum;
    }

    /// `n` per 1000 man-ticks of walking.
    pub fn per_1000_walk(&self, n: u64) -> f32 {
        n as f32 * 1000.0 / self.walk_ticks.max(1) as f32
    }

    /// `n` per 1000 man-ticks of standing settled.
    pub fn per_1000_settled(&self, n: u64) -> f32 {
        n as f32 * 1000.0 / self.settled_ticks.max(1) as f32
    }

    /// Root mean square change of a walking man's velocity per tick, in strides: 0 for a
    /// man walking straight at an even pace.
    pub fn jerk(&self) -> f32 {
        (self.jerk_sum / self.walk_ticks.max(1) as f64).sqrt() as f32
    }

    pub fn header() -> String {
        format!(
            "{:<24} {:>9} {:>7} {:>7} {:>7} {:>7} {:>7} {:>7} {:>7} {:>7} {:>7} {:>7} {:>6} {:>6} {:>6} {:>7} {:>7}",
            "per 1000 walking man-ticks",
            "walked",
            "jerk",
            "revers",
            "ordered",
            "swerve",
            "surge",
            "spike",
            "halts",
            "pacing",
            "shuffle",
            "stacked",
            "pushes",
            "warps",
            "strays",
            "ctr-rev",
            "flips%"
        )
    }

    pub fn line(&self, name: &str) -> String {
        format!(
            "{:<24} {:>9} {:>7.3} {:>7.2} {:>7.2} {:>7.2} {:>7.2} {:>7.2} {:>7.2} {:>7.3} {:>7.2} {:>7.2} {:>6} {:>6} {:>6} {:>7.2} {:>7.2}",
            name,
            self.walk_ticks,
            self.jerk(),
            self.per_1000_walk(self.reversals),
            self.per_1000_walk(self.reversals_ordered),
            self.per_1000_walk(self.swerves),
            self.per_1000_walk(self.surges),
            self.per_1000_walk(self.spikes),
            self.per_1000_walk(self.micro_halts),
            self.per_1000_walk(self.pacing),
            self.per_1000_settled(self.shuffles),
            self.per_1000_settled(self.stacked),
            self.pushes,
            self.warps,
            self.strays,
            self.centre_reversals as f32 * 1000.0 / self.centre_walk_ticks.max(1) as f32,
            self.flips as f32 * 100.0 / self.errands.max(1) as f32,
        )
    }
}

#[derive(Debug, Clone, Default)]
struct ManTrack {
    x: f32,
    z: f32,
    step: (f32, f32),
    /// Ticks walked in a row, and stood since.
    walked: u16,
    stood: u16,
    /// Settled ticks in a row he was within [`STACKED_M`] of a squadmate.
    close: u16,
    trail: VecDeque<(f32, f32)>,
}

#[derive(Debug, Clone, Default)]
struct WalkTrack {
    models: u32,
    x: f32,
    z: f32,
    step: (f32, f32),
    men: Vec<ManTrack>,
    goal: Option<(f32, f32)>,
    goal_tick: u64,
    /// Its goal changed while it went over a wall: it sets off when it has landed.
    lands_first: bool,
    settled: u32,
    /// The last errands `(x, z, tick)`.
    errands: VecDeque<(f32, f32, u64)>,
}

/// One jerk worth looking at.
#[derive(Debug, Clone, PartialEq)]
pub struct FlowCase {
    pub tick: u64,
    pub squad: SquadId,
    pub what: &'static str,
    pub man: usize,
    pub at: (f32, f32),
    pub detail: String,
}

/// Follows every soldier on foot ([module docs](self)).
#[derive(Debug, Clone, Default)]
pub struct FlowProbe {
    pub counts: FlowCounts,
    tracks: BTreeMap<SquadId, WalkTrack>,
    /// Keeps the first cases of each kind when above 0.
    pub keep_cases: usize,
    pub cases: Vec<FlowCase>,
    kept: BTreeMap<&'static str, usize>,
}

/// Whether the probe follows `sq`: soldiers standing in the open field.
fn on_foot_in_field(world: &SimWorld, sq: &Squad) -> bool {
    sq.models > 0
        && !sq.role.is_vehicle()
        && sq.garrisoned_in.is_none()
        && sq.boarded_in.is_none()
        && !world.squad_walking_on(sq.id)
}

fn len(v: (f32, f32)) -> f32 {
    v.0.phypot(v.1)
}

fn turn_between(a: (f32, f32), b: (f32, f32)) -> f32 {
    wrap_angle(a.0.patan2(a.1) - b.0.patan2(b.1)).abs()
}

impl FlowProbe {
    pub fn new() -> Self {
        Self::default()
    }

    /// Keep the first `n` cases of each kind for [`Self::cases`].
    pub fn keeping(n: usize) -> Self {
        Self {
            keep_cases: n,
            ..Self::default()
        }
    }

    fn case(
        &mut self,
        what: &'static str,
        tick: u64,
        squad: SquadId,
        man: usize,
        at: (f32, f32),
        detail: impl FnOnce() -> String,
    ) {
        if self.keep_cases == 0 {
            return;
        }
        let n = self.kept.entry(what).or_insert(0);
        if *n < self.keep_cases {
            *n += 1;
            self.cases.push(FlowCase {
                tick,
                squad,
                what,
                man,
                at,
                detail: detail(),
            });
        }
    }

    pub fn on_tick(&mut self, world: &SimWorld) {
        let tick = world.tick;
        let mut tracks = std::mem::take(&mut self.tracks);
        tracks.retain(|id, _| world.squads.contains_key(id));
        for sq in world.squads.values() {
            if !on_foot_in_field(world, sq) {
                tracks.remove(&sq.id);
                continue;
            }
            let men = (sq.models as usize).min(sq.slot_offsets.len());
            let spot = |i: usize| {
                let (ox, oz) = sq.slot_offsets[i];
                (sq.x + ox, sq.z + oz)
            };
            let fresh = tracks
                .get(&sq.id)
                .is_none_or(|t| t.models != sq.models || t.men.len() != men);
            if fresh {
                let old = tracks.remove(&sq.id);
                let had = old.as_ref().map_or(men, |t| t.men.len());
                for i in had..men {
                    if len(sq.slot_offsets[i]) > STRAY_M {
                        self.counts.strays += 1;
                        let at = spot(i);
                        self.case("stray", tick, sq.id, i, at, || {
                            format!(
                                "{:.0} m from '{}'",
                                len(sq.slot_offsets[i]),
                                sq.display_name
                            )
                        });
                    }
                }
                tracks.insert(
                    sq.id,
                    WalkTrack {
                        models: sq.models,
                        x: sq.x,
                        z: sq.z,
                        men: (0..men)
                            .map(|i| ManTrack {
                                x: spot(i).0,
                                z: spot(i).1,
                                ..Default::default()
                            })
                            .collect(),
                        goal: old.as_ref().and_then(|t| t.goal).or(sq.target_pos),
                        goal_tick: old.as_ref().map_or(tick, |t| t.goal_tick),
                        errands: old.map(|t| t.errands).unwrap_or_default(),
                        ..Default::default()
                    },
                );
                continue;
            }
            let track = tracks.get_mut(&sq.id).expect("just checked");
            // What a stride is right now: the squad's own pace, or faster when it runs.
            let stride = (sq.speed.max(sq.cur_speed) * SIM_DT).max(0.05);

            // Orders and errands.
            let moved_goal = match (track.goal, sq.target_pos) {
                (Some(a), Some(b)) => dist_sq(a.0, a.1, b.0, b.1) > GOAL_CHANGE_M * GOAL_CHANGE_M,
                (None, None) => false,
                _ => true,
            };
            let over_a_wall = world.is_vaulting(sq.id);
            if moved_goal || track.lands_first {
                track.goal_tick = tick;
                track.lands_first = over_a_wall;
            }
            if let Some(g) = sq.target_pos {
                let new_errand = track
                    .errands
                    .back()
                    .is_none_or(|e| dist_sq(e.0, e.1, g.0, g.1) > ERRAND_M * ERRAND_M);
                if new_errand {
                    self.counts.errands += 1;
                    let n = track.errands.len();
                    if n >= 2 {
                        let before = track.errands[n - 2];
                        let last = track.errands[n - 1];
                        if dist_sq(before.0, before.1, g.0, g.1) <= ERRAND_BACK_M * ERRAND_BACK_M
                            && tick.saturating_sub(last.2) <= FLIP_TICKS
                        {
                            self.counts.flips += 1;
                            self.case("flip-flop", tick, sq.id, 0, (sq.x, sq.z), || {
                                format!("back to ({:.0}, {:.0}), order {:?}", g.0, g.1, sq.order)
                            });
                        }
                    }
                    track.errands.push_back((g.0, g.1, tick));
                    if track.errands.len() > 3 {
                        track.errands.pop_front();
                    }
                }
            }
            track.goal = sq.target_pos;
            let ordered = tick.saturating_sub(track.goal_tick) <= ORDER_TICKS;

            // The squad's centre.
            let step = (sq.x - track.x, sq.z - track.z);
            let walking = len(step) > WALK_SHARE * stride;
            if walking && len(step) < WARP_M {
                self.counts.centre_walk_ticks += 1;
                if len(track.step) > WALK_SHARE * stride
                    && turn_between(step, track.step) > REVERSAL_RAD
                    && !ordered
                {
                    self.counts.centre_reversals += 1;
                    self.case("centre-reversal", tick, sq.id, 0, (sq.x, sq.z), || {
                        format!(
                            "order {:?} goal {:?} retreat {}",
                            sq.order, sq.target_pos, sq.retreating
                        )
                    });
                }
            }
            let errand = sq.target_pos.is_some() || !sq.waypoints.is_empty() || sq.retreating;
            if errand || sq.dodge_timer_secs > 0.0 {
                track.settled = 0;
            } else {
                track.settled = track.settled.saturating_add(1);
            }
            let settled = track.settled >= SETTLED_TICKS;
            if settled && len(step) > 0.02 {
                self.counts.pushes += 1;
                self.case("push", tick, sq.id, 0, (sq.x, sq.z), || {
                    format!(
                        "'{}' {:.2} m, order {:?}",
                        sq.display_name,
                        len(step),
                        sq.order
                    )
                });
            }
            track.x = sq.x;
            track.z = sq.z;
            track.step = step;

            // The men.
            for i in 0..men {
                let at = spot(i);
                let m = &mut track.men[i];
                let s = (at.0 - m.x, at.1 - m.z);
                let l = len(s);
                let before = len(m.step);
                self.counts.man_ticks += 1;
                if l > WARP_M {
                    self.counts.warps += 1;
                    *m = ManTrack {
                        x: at.0,
                        z: at.1,
                        ..Default::default()
                    };
                    let (id, order) = (sq.id, sq.order);
                    self.case("warp", tick, id, i, at, || {
                        format!("{l:.1} m, order {order:?}")
                    });
                    continue;
                }
                let mut found: Option<(&'static str, f32)> = None;
                if l > WALK_SHARE * stride {
                    self.counts.walk_ticks += 1;
                    let dv = (s.0 - m.step.0, s.1 - m.step.1);
                    self.counts.jerk_sum += f64::from((len(dv) / stride).powi(2));
                    if l > SPIKE_SHARE * stride {
                        self.counts.spikes += 1;
                        found = Some(("spike", l / stride));
                    }
                    if before > WALK_SHARE * stride {
                        let turn = turn_between(s, m.step);
                        if turn > REVERSAL_RAD {
                            if ordered {
                                self.counts.reversals_ordered += 1;
                            } else {
                                self.counts.reversals += 1;
                                found = Some(("reversal", turn.to_degrees()));
                            }
                        } else if turn > SWERVE_RAD && !ordered {
                            self.counts.swerves += 1;
                            found = Some(("swerve", turn.to_degrees()));
                        }
                        if (l - before).abs() > SURGE_SHARE * stride {
                            self.counts.surges += 1;
                            found = found.or(Some(("surge", (l - before) / stride)));
                        }
                    }
                    if m.walked == 0
                        && (1..=MICRO_HALT_TICKS).contains(&m.stood)
                        && errand
                        && !ordered
                    {
                        self.counts.micro_halts += 1;
                        found = found.or(Some(("micro-halt", f32::from(m.stood))));
                    }
                    m.walked = m.walked.saturating_add(1);
                } else {
                    if m.walked > 0 {
                        // A stop only counts between two walks of a couple of ticks.
                        m.stood = if m.walked >= 2 { 0 } else { MICRO_HALT_TICKS };
                    }
                    m.walked = 0;
                    if l < STAND_SHARE * stride || m.stood > 0 {
                        m.stood = m.stood.saturating_add(1);
                    }
                }
                if settled {
                    self.counts.settled_ticks += 1;
                    if l > SHUFFLE_M {
                        self.counts.shuffles += 1;
                        found = found.or(Some(("shuffle", l)));
                    }
                    let mate = (0..men)
                        .filter(|&j| j != i)
                        .map(|j| len((spot(j).0 - at.0, spot(j).1 - at.1)))
                        .fold(f32::MAX, f32::min);
                    m.close = if mate < STACKED_M {
                        m.close.saturating_add(1)
                    } else {
                        0
                    };
                    if m.close > STACKED_TICKS {
                        self.counts.stacked += 1;
                        // One case for every ten seconds a squad stands so.
                        if track.settled % 80 == SETTLED_TICKS {
                            found = found.or(Some(("stacked", mate)));
                        }
                    }
                } else {
                    m.close = 0;
                }
                m.trail.push_back(at);
                if m.trail.len() > PACE_WINDOW {
                    let from = m.trail[0];
                    let path: f32 = m
                        .trail
                        .iter()
                        .zip(m.trail.iter().skip(1))
                        .map(|(a, b)| len((b.0 - a.0, b.1 - a.1)))
                        .sum();
                    let net = len((at.0 - from.0, at.1 - from.1));
                    if path >= PACE_PATH_M && net < PACE_NET_SHARE * path && !ordered {
                        self.counts.pacing += 1;
                        m.trail.clear();
                        found = Some(("pacing", path));
                    } else {
                        m.trail.pop_front();
                    }
                }
                m.step = s;
                m.x = at.0;
                m.z = at.1;
                if let Some((what, v)) = found {
                    self.case(what, tick, sq.id, i, at, || {
                        format!(
                            "{v:.2}; '{}' order {:?} goal {:?} retreat {} centre step {:.2} of {:.2}",
                            sq.display_name,
                            sq.order,
                            sq.target_pos,
                            sq.retreating,
                            len(step),
                            stride
                        )
                    });
                }
            }
        }
        self.tracks = tracks;
    }
}

// ---- how well the armies are fought ----------------------------------------------------------

/// A vehicle under this share of its health is in trouble.
const VEHICLE_LOW: f32 = 0.55;
/// ... and saved when it is back above this.
const VEHICLE_SAVED: f32 = 0.8;
/// A squad that fired or was hit this recently is fighting (ticks).
const FIGHT_TICKS: u64 = 3 * SIM_TICK_HZ as u64;
/// Radius round British signal smoke that counts as standing in the barrage (m).
const SMOKE_REACH_M: f32 = 14.0;
/// An enemy this near is one a set-up gun should be facing (m).
const GUN_WATCH_M: f32 = 45.0;

/// Counts of one player's (or one army's) match; add them up with [`BattleCounts::add`].
#[derive(Debug, Clone, Default)]
pub struct BattleCounts {
    pub seats: u32,
    pub ticks: u64,
    /// Fielded and lost, by kind: infantry, team weapons, vehicles.
    pub built: [u32; 3],
    pub lost: [u32; 3],
    /// Squads finished off among the enemy.
    pub wiped_enemy: u32,
    pub damage_dealt: f64,
    pub damage_taken: f64,
    /// Ticks vehicles lived, for the average life.
    pub vehicle_ticks: u64,
    /// Times a vehicle fell under 55% health, and came back above 80%.
    pub vehicle_low: u32,
    pub vehicle_saved: u32,
    /// Ticks foot squads fought in the field, and those with cover or a house round them.
    pub fight_ticks: u64,
    pub covered_ticks: u64,
    /// The same for squads that were standing still.
    pub fight_still_ticks: u64,
    pub covered_still_ticks: u64,
    /// The same for British Infantry Sections and Royal Engineers.
    pub tommy_ticks: u64,
    pub tommy_covered: u64,
    /// Enemy grenades and satchels that burst within reach of a squad, squads caught in
    /// them, and squads that stood in the blast when it was thrown.
    pub blasts: u32,
    pub blast_caught: u32,
    pub blast_threatened: u32,
    /// Squad-ticks inside enemy red signal smoke.
    pub smoke_ticks: u64,
    /// Set-up guns with an enemy near: ticks, and ticks with that enemy in the arc.
    pub gun_ticks: u64,
    pub gun_facing: u64,
    /// Weapons taken from racks and field upgrades fitted.
    pub rack_weapons: u32,
    /// First tick each base tier stood (summed over seats that got there), and seats.
    pub tier_tick_sum: [u64; 5],
    pub tier_seats: [u32; 5],
    pub first_vehicle_sum: u64,
    pub first_vehicle_seats: u32,
    pub first_armor_sum: u64,
    pub first_armor_seats: u32,
    /// Bank summed over ticks.
    pub float_sum: [f64; 3],
    pub float_ticks: u64,
    pub vp_diff: i64,
    /// Manpower, munitions and fuel earned, and paid out in all.
    pub earned: [f64; 3],
    pub paid: [f64; 3],
    /// What the player's own orders cost, by [`SPENDING`] kind.
    pub spent: [[f64; 3]; SPENDING.len()],
    /// Victory, fuel, munitions and plain points the team held, summed over ticks.
    pub held: [u64; 4],
    /// Squads in the field at 5, 10, 15 and 20 minutes: infantry, team weapons, vehicles.
    pub army_at: [[u32; 3]; 4],
    pub army_seats: [u32; 4],
    /// Squad-seconds by what they were spent on ([`DOING`]), for infantry, team weapons and
    /// vehicles.
    pub doing: [[u64; DOING.len()]; 3],
    /// Retreats that ended at home, the ticks spent there, and the squads' health (a missing
    /// man counts as none) when they came and when they left again.
    pub home_stays: u32,
    pub home_ticks: u64,
    pub home_in: f64,
    pub home_out: f64,
}

/// What a squad does with its time ([`BattleCounts::doing`]): on the march, fighting where it
/// stands, standing in the circle of a point that is not all its side's, at its base, running
/// home, in a house, building or repairing, watching a point of its own, standing beside a
/// point that is not (without taking it), hanging on an order it does not carry out, or idle.
pub const DOING: [&str; 11] = [
    "march", "fight", "taking", "base", "retreat", "house", "works", "guard", "beside", "hung",
    "idle",
];

/// What a player's orders spend on ([`BattleCounts::spent`]).
pub const SPENDING: [&str; 6] = ["units", "refill", "tech", "arms", "powers", "works"];

/// The [`SPENDING`] kind of an order that costs something.
fn spending_kind(cmd: &crate::SimCommand) -> usize {
    use crate::SimCommand as C;
    match cmd {
        C::Produce { .. }
        | C::ProduceVariant { .. }
        | C::ProduceRetail { .. }
        | C::CallInEmergencyEngineers => 0,
        C::Reinforce { .. } | C::CancelReinforce { .. } => 1,
        C::BuildStructure { .. }
        | C::ResearchUpgrade { .. }
        | C::ResearchFactionTech { .. }
        | C::ResearchBuildingTech { .. }
        | C::CancelBuilding { .. }
        | C::DeploySwsTruck { .. }
        | C::SendSwsTruck { .. } => 2,
        C::UpgradeSquad { .. }
        | C::UpgradeSquadCommander { .. }
        | C::PurchaseSquadKitUpgrade { .. } => 3,
        C::BuildFieldDefense { .. }
        | C::BuildRetailConstruction { .. }
        | C::PlantTripwireFlare { .. }
        | C::UpgradeBunker { .. }
        | C::UpgradeMortarPit { .. }
        | C::RepairBaseModule { .. } => 5,
        C::Queued(inner) => spending_kind(inner),
        _ => 4,
    }
}

impl BattleCounts {
    pub fn add(&mut self, o: &BattleCounts) {
        for (row, from) in self.doing.iter_mut().zip(&o.doing) {
            for (n, m) in row.iter_mut().zip(from) {
                *n += m;
            }
        }
        self.home_stays += o.home_stays;
        self.home_ticks += o.home_ticks;
        self.home_in += o.home_in;
        self.home_out += o.home_out;
        for i in 0..3 {
            self.earned[i] += o.earned[i];
            self.paid[i] += o.paid[i];
            for (row, from) in self.spent.iter_mut().zip(&o.spent) {
                row[i] += from[i];
            }
        }
        for i in 0..4 {
            self.held[i] += o.held[i];
            self.army_seats[i] += o.army_seats[i];
            for k in 0..3 {
                self.army_at[i][k] += o.army_at[i][k];
            }
        }
        self.seats += o.seats;
        self.ticks += o.ticks;
        for i in 0..3 {
            self.built[i] += o.built[i];
            self.lost[i] += o.lost[i];
            self.float_sum[i] += o.float_sum[i];
        }
        self.wiped_enemy += o.wiped_enemy;
        self.damage_dealt += o.damage_dealt;
        self.damage_taken += o.damage_taken;
        self.vehicle_ticks += o.vehicle_ticks;
        self.vehicle_low += o.vehicle_low;
        self.vehicle_saved += o.vehicle_saved;
        self.fight_ticks += o.fight_ticks;
        self.covered_ticks += o.covered_ticks;
        self.fight_still_ticks += o.fight_still_ticks;
        self.covered_still_ticks += o.covered_still_ticks;
        self.tommy_ticks += o.tommy_ticks;
        self.tommy_covered += o.tommy_covered;
        self.blasts += o.blasts;
        self.blast_caught += o.blast_caught;
        self.blast_threatened += o.blast_threatened;
        self.smoke_ticks += o.smoke_ticks;
        self.gun_ticks += o.gun_ticks;
        self.gun_facing += o.gun_facing;
        self.rack_weapons += o.rack_weapons;
        for i in 0..5 {
            self.tier_tick_sum[i] += o.tier_tick_sum[i];
            self.tier_seats[i] += o.tier_seats[i];
        }
        self.first_vehicle_sum += o.first_vehicle_sum;
        self.first_vehicle_seats += o.first_vehicle_seats;
        self.first_armor_sum += o.first_armor_sum;
        self.first_armor_seats += o.first_armor_seats;
        self.float_ticks += o.float_ticks;
        self.vp_diff += o.vp_diff;
    }

    fn pct(n: u64, of: u64) -> f32 {
        n as f32 * 100.0 / of.max(1) as f32
    }

    pub fn cover_pct(&self) -> f32 {
        Self::pct(self.covered_ticks, self.fight_ticks)
    }

    pub fn cover_still_pct(&self) -> f32 {
        Self::pct(self.covered_still_ticks, self.fight_still_ticks)
    }

    pub fn vehicle_survival_pct(&self) -> f32 {
        let built = self.built[2].max(1);
        100.0 * (1.0 - self.lost[2] as f32 / built as f32)
    }

    pub fn infantry_loss_pct(&self) -> f32 {
        100.0 * (self.lost[0] + self.lost[1]) as f32 / (self.built[0] + self.built[1]).max(1) as f32
    }

    fn minutes(sum: u64, seats: u32) -> String {
        if seats == 0 {
            "-".to_string()
        } else {
            format!(
                "{:.1}",
                sum as f32 / seats as f32 / (SIM_TICK_HZ as f32 * 60.0)
            )
        }
    }

    pub fn header() -> String {
        format!(
            "{:<8} {:>5} {:>7} {:>9} {:>9} {:>9} {:>6} {:>7} {:>8} {:>7} {:>7} {:>7} {:>7} {:>9} {:>6} {:>5} {:>5}",
            "army",
            "seats",
            "VPdiff",
            "inf b/l",
            "team b/l",
            "veh b/l",
            "vehOK%",
            "saved",
            "dmg d/t",
            "cover%",
            "still%",
            "tommy%",
            "blast",
            "caught/th",
            "smoke",
            "gun%",
            "racks"
        )
    }

    pub fn line(&self, name: &str) -> String {
        let n = self.seats.max(1) as f32;
        format!(
            "{:<8} {:>5} {:>+7.0} {:>9} {:>9} {:>9} {:>6.1} {:>7} {:>8.2} {:>7.1} {:>7.1} {:>7} {:>7} {:>9} {:>6} {:>5.0} {:>5}",
            name,
            self.seats,
            self.vp_diff as f32 / n,
            format!("{}/{}", self.built[0], self.lost[0]),
            format!("{}/{}", self.built[1], self.lost[1]),
            format!("{}/{}", self.built[2], self.lost[2]),
            self.vehicle_survival_pct(),
            format!("{}/{}", self.vehicle_saved, self.vehicle_low),
            self.damage_dealt / self.damage_taken.max(1.0),
            self.cover_pct(),
            self.cover_still_pct(),
            if self.tommy_ticks == 0 {
                "-".to_string()
            } else {
                format!("{:.1}", Self::pct(self.tommy_covered, self.tommy_ticks))
            },
            self.blasts,
            format!("{}/{}", self.blast_caught, self.blast_threatened),
            self.smoke_ticks,
            Self::pct(self.gun_facing, self.gun_ticks),
            self.rack_weapons,
        )
    }

    pub fn tech_header() -> String {
        format!(
            "{:<8} {:>11} {:>11} {:>11} {:>11} {:>8} {:>8} {:>7} {:>7} {:>7} {:>8} {:>22}",
            "army",
            "T1 min",
            "T2 min",
            "T3 min",
            "T4 min",
            "vehicle",
            "armour",
            "avg MP",
            "avg mun",
            "avg fuel",
            "veh life",
            "home: n, secs, health"
        )
    }

    pub fn doing_header() -> String {
        let mut s = format!("{:<14}", "% of the time");
        for d in DOING {
            s += &format!(" {d:>8}");
        }
        s
    }

    /// What squads of `kind` (0 infantry, 1 team weapons, 2 vehicles) did with their time.
    pub fn doing_line(&self, name: &str, kind: usize) -> String {
        let row = &self.doing[kind];
        let all = row.iter().sum::<u64>().max(1) as f64;
        let mut s = format!("{name:<14}");
        for n in row {
            s += &format!(" {:>8.1}", *n as f64 * 100.0 / all);
        }
        s
    }

    pub fn economy_header() -> String {
        format!(
            "{:<8} {:>14} {:>14} {:>11} {:>11} {:>11} {:>11} {:>13} {:>11} {:>19} {:>9} {:>9} {:>9} {:>9}",
            "army",
            "earned",
            "paid",
            "units",
            "refill",
            "tech",
            "arms",
            "powers",
            "works",
            "held VP/fu/mu/pl",
            "5 min",
            "10 min",
            "15 min",
            "20 min"
        )
    }

    /// Manpower/munitions/fuel a seat, and its squads in the field at each mark
    /// (infantry+team weapons+vehicles).
    pub fn economy_line(&self, name: &str) -> String {
        let n = f64::from(self.seats.max(1));
        let cash = |r: &[f64; 3]| format!("{:.0}/{:.0}/{:.0}", r[0] / n, r[1] / n, r[2] / n);
        let t = self.ticks.max(1) as f64;
        let army = |i: usize| {
            let s = self.army_seats[i].max(1) as f32;
            let a = &self.army_at[i];
            format!(
                "{:.1}+{:.1}+{:.1}",
                a[0] as f32 / s,
                a[1] as f32 / s,
                a[2] as f32 / s
            )
        };
        format!(
            "{:<8} {:>14} {:>14} {:>11} {:>11} {:>11} {:>11} {:>13} {:>11} {:>19} {:>9} {:>9} {:>9} {:>9}",
            name,
            cash(&self.earned),
            cash(&self.paid),
            cash(&self.spent[0]),
            cash(&self.spent[1]),
            cash(&self.spent[2]),
            cash(&self.spent[3]),
            cash(&self.spent[4]),
            cash(&self.spent[5]),
            format!(
                "{:.1}/{:.1}/{:.1}/{:.1}",
                self.held[0] as f64 / t,
                self.held[1] as f64 / t,
                self.held[2] as f64 / t,
                self.held[3] as f64 / t
            ),
            army(0),
            army(1),
            army(2),
            army(3),
        )
    }

    pub fn tech_line(&self, name: &str) -> String {
        let tier = |i: usize| {
            format!(
                "{} ({}/{})",
                Self::minutes(self.tier_tick_sum[i], self.tier_seats[i]),
                self.tier_seats[i],
                self.seats
            )
        };
        let f = self.float_ticks.max(1) as f64;
        format!(
            "{:<8} {:>11} {:>11} {:>11} {:>11} {:>8} {:>8} {:>7.0} {:>7.0} {:>7.0} {:>7.1}m {:>22}",
            name,
            tier(1),
            tier(2),
            tier(3),
            tier(4),
            Self::minutes(self.first_vehicle_sum, self.first_vehicle_seats),
            Self::minutes(self.first_armor_sum, self.first_armor_seats),
            self.float_sum[0] / f,
            self.float_sum[1] / f,
            self.float_sum[2] / f,
            self.vehicle_ticks as f32 / self.built[2].max(1) as f32 / (SIM_TICK_HZ as f32 * 60.0),
            {
                let n = f64::from(self.home_stays.max(1));
                format!(
                    "{:.1} {:.0} s {:.0}>{:.0}%",
                    f64::from(self.home_stays) / f64::from(self.seats.max(1)),
                    self.home_ticks as f64 / n / f64::from(SIM_TICK_HZ),
                    self.home_in * 100.0 / n,
                    self.home_out * 100.0 / n
                )
            }
        )
    }
}

#[derive(Debug, Clone)]
struct UnitTrack {
    owner: PlayerId,
    role: SquadRole,
    low: bool,
    /// [`rack_weapons`] it carried.
    fitted: u32,
    x: f32,
    z: f32,
    /// Where it was a second ago.
    was: (f32, f32),
    /// Running home; and since when it is there, with the health it came with.
    running: bool,
    home: Option<(u64, f32)>,
}

#[derive(Debug, Clone)]
struct BlastTrack {
    team: u8,
    at: (f32, f32),
    radius: f32,
    /// Squads standing in it when it was thrown.
    threatened: Vec<SquadId>,
}

/// Follows every player's squads ([module docs](self)).
#[derive(Debug, Clone, Default)]
pub struct BattleProbe {
    pub players: Vec<BattleCounts>,
    factions: Vec<Faction>,
    units: BTreeMap<SquadId, UnitTrack>,
    blasts: BTreeMap<u32, BlastTrack>,
    tiers: Vec<[bool; 5]>,
}

fn kind_slot(role: SquadRole) -> usize {
    if role.is_vehicle() {
        2
    } else if role.is_team_weapon() {
        1
    } else {
        0
    }
}

/// The [`DOING`] slot of `sq`, which moved in the last second or not.
fn occupation(world: &SimWorld, sq: &crate::Squad, went: bool) -> usize {
    use crate::OrderKind as O;
    // A tank gun loads for five seconds: it fights on between its shots.
    let shot = 3.0f32.max(sq.weapon.cooldown_secs + 1.5);
    let fresh = sq
        .last_combat_tick
        .is_some_and(|t| world.tick.saturating_sub(t) as f32 <= SIM_TICK_HZ as f32 * shot);
    if sq.retreating {
        return 4;
    }
    if sq.garrisoned_in.is_some() || sq.boarded_in.is_some() {
        return 5;
    }
    if went {
        return 0;
    }
    let taking = crate::squad_capture_eligible(sq, &world.squads)
        && world.points.iter().any(|p| {
            !crate::point_fully_held_by(p, sq.team) && crate::squad_in_capture_circle(sq, p.x, p.z)
        });
    if taking {
        return 2;
    }
    if fresh {
        return 1;
    }
    if matches!(
        sq.order,
        O::ConstructBuilding(_)
            | O::ConstructDefense(_)
            | O::RepairVehicle(_)
            | O::RepairBaseModule(_)
            | O::RecrewWeapon(_)
            | O::RecrewVehicle(_)
    ) {
        return 6;
    }
    let home = world
        .players
        .get(sq.owner as usize)
        .map_or((sq.x, sq.z), |p| (p.hq_x, p.hq_z));
    if dist_sq(sq.x, sq.z, home.0, home.1) <= 36.0 * 36.0 {
        return 3;
    }
    let near = world
        .points
        .iter()
        .find(|p| dist_sq(p.x, p.z, sq.x, sq.z) <= 16.0 * 16.0);
    match near {
        Some(p) if !crate::point_fully_held_by(p, sq.team) => 8,
        _ if sq.target_pos.is_some() || !matches!(sq.order, O::None) => 9,
        Some(_) => 7,
        None => 10,
    }
}

fn tier_of(kind: BuildingKind) -> usize {
    match kind {
        BuildingKind::Hq | BuildingKind::BaseBunker => 0,
        BuildingKind::Barracks => 1,
        BuildingKind::SupportDepot => 2,
        BuildingKind::MotorPool => 3,
        BuildingKind::TankDepot => 4,
    }
}

/// Whether any man of `sq` stands within `radius` of `at`.
fn man_within(sq: &Squad, at: (f32, f32), radius: f32) -> bool {
    let r2 = radius * radius;
    if sq.role.is_vehicle() {
        return dist_sq(sq.x, sq.z, at.0, at.1) <= r2;
    }
    sq.slot_offsets
        .iter()
        .take(sq.models as usize)
        .any(|&(ox, oz)| dist_sq(sq.x + ox, sq.z + oz, at.0, at.1) <= r2)
}

/// Weapons from the racks (BAR, bazooka, Bren, PIAT) a squad carries, each man's own.
fn rack_weapons(sq: &crate::Squad) -> u32 {
    use SquadUpgrade as U;
    let rack = |u: &Option<U>| matches!(u, Some(U::Bar | U::Bazooka | U::Bren | U::Piat));
    let slots = sq.slot_weapons.iter().filter(|w| rack(&w.upgrade));
    slots.map(|w| w.carriers).sum()
}

impl BattleProbe {
    pub fn new(world: &SimWorld) -> Self {
        let mut probe = Self {
            players: world
                .players
                .iter()
                .map(|_| BattleCounts {
                    seats: 1,
                    ..Default::default()
                })
                .collect(),
            factions: world.players.iter().map(|p| p.faction).collect(),
            tiers: vec![[false; 5]; world.players.len()],
            ..Default::default()
        };
        probe.on_tick(world);
        probe
    }

    /// Note what one order of `player` cost: its bank before and after the order.
    pub fn note_order(
        &mut self,
        player: PlayerId,
        cmd: &crate::SimCommand,
        before: [f32; 3],
        after: [f32; 3],
    ) {
        let Some(c) = self.players.get_mut(player as usize) else {
            return;
        };
        let row = &mut c.spent[spending_kind(cmd)];
        for i in 0..3 {
            row[i] += f64::from(before[i] - after[i]);
        }
    }

    /// Counts per army, over every seat that played it.
    pub fn by_faction(&self) -> Vec<(Faction, BattleCounts)> {
        let mut out: Vec<(Faction, BattleCounts)> = Vec::new();
        for (f, c) in self.factions.iter().zip(&self.players) {
            match out.iter_mut().find(|(g, _)| g == f) {
                Some((_, sum)) => sum.add(c),
                None => out.push((*f, c.clone())),
            }
        }
        out
    }

    pub fn on_tick(&mut self, world: &SimWorld) {
        let tick = world.tick;
        self.note_units(world, tick);
        self.note_blasts(world);
        self.note_fights(world, tick);
        for (i, p) in world.players.iter().enumerate() {
            let Some(c) = self.players.get_mut(i) else {
                continue;
            };
            c.ticks += 1;
            c.float_ticks += 1;
            c.float_sum[0] += f64::from(p.resources.manpower);
            c.float_sum[1] += f64::from(p.resources.munitions);
            c.float_sum[2] += f64::from(p.resources.fuel);
            if let Some(ms) = world.match_stats.players.get(i) {
                c.wiped_enemy = ms.squads_wiped;
                c.damage_dealt = f64::from(ms.damage_dealt);
                c.damage_taken = f64::from(ms.damage_taken);
                c.earned = [
                    ms.manpower_gathered,
                    ms.munitions_gathered,
                    ms.fuel_gathered,
                ]
                .map(f64::from);
                c.paid = [ms.manpower_spent, ms.munitions_spent, ms.fuel_spent].map(f64::from);
            }
            let team = (p.team as usize).min(1);
            c.vp_diff = i64::from(world.team_vp[team]) - i64::from(world.team_vp[1 - team]);
            for pt in world
                .points
                .iter()
                .filter(|pt| pt.owner_team == Some(p.team))
            {
                let k = match pt.kind {
                    crate::PointKind::Victory => 0,
                    crate::PointKind::Fuel => 1,
                    crate::PointKind::Munition => 2,
                    crate::PointKind::Strategic => 3,
                };
                c.held[k] += 1;
            }
            let mark = SIM_TICK_HZ as u64 * 300;
            // The last mark one tick early: a match stops at its twentieth minute.
            if (tick + 1).is_multiple_of(mark) && (1..=4).contains(&((tick + 1) / mark)) {
                let m = ((tick + 1) / mark) as usize - 1;
                c.army_seats[m] += 1;
                for sq in world.squads.values().filter(|s| {
                    s.owner == p.id && s.models > 0 && !s.retail_squad.contains("sws_halftrack")
                }) {
                    c.army_at[m][kind_slot(sq.role)] += 1;
                }
            }
        }
        for b in world.buildings.iter().filter(|b| b.is_complete()) {
            let i = b.owner as usize;
            let t = tier_of(b.kind);
            let Some(tiers) = self.tiers.get_mut(i) else {
                continue;
            };
            if !tiers[t] {
                tiers[t] = true;
                self.players[i].tier_seats[t] += 1;
                self.players[i].tier_tick_sum[t] += tick;
            }
        }
    }

    fn note_units(&mut self, world: &SimWorld, tick: u64) {
        let gone: Vec<SquadId> = self
            .units
            .keys()
            .copied()
            .filter(|id| !world.squads.contains_key(id))
            .collect();
        for id in gone {
            let t = self.units.remove(&id).expect("listed");
            // Merged into a gun crew, not killed.
            if world.last_recrewed_donor_ids.contains(&id) {
                continue;
            }
            if let Some(c) = self.players.get_mut(t.owner as usize) {
                c.lost[kind_slot(t.role)] += 1;
            }
        }
        for sq in world.squads.values() {
            // An OKW supply truck is a building on wheels, not armour.
            if sq.models == 0 || sq.retail_squad.contains("sws_halftrack") {
                continue;
            }
            let Some(c) = self.players.get_mut(sq.owner as usize) else {
                continue;
            };
            let fitted = rack_weapons(sq);
            let track = self.units.entry(sq.id).or_insert_with(|| {
                c.built[kind_slot(sq.role)] += 1;
                if sq.role.is_vehicle() && c.first_vehicle_seats == 0 {
                    c.first_vehicle_seats = 1;
                    c.first_vehicle_sum = tick;
                }
                if sq.role.is_heavy_armor() && c.first_armor_seats == 0 {
                    c.first_armor_seats = 1;
                    c.first_armor_sum = tick;
                }
                UnitTrack {
                    owner: sq.owner,
                    role: sq.role,
                    low: false,
                    fitted,
                    x: sq.x,
                    z: sq.z,
                    was: (sq.x, sq.z),
                    running: false,
                    home: None,
                }
            });
            if track.running && !sq.retreating {
                track.home = Some((tick, sq.hp_ratio()));
            }
            track.running = sq.retreating;
            if let Some((since, fit)) = track.home {
                let hq = world.players.get(sq.owner as usize);
                let hq = hq.map_or((sq.x, sq.z), |p| (p.hq_x, p.hq_z));
                if sq.retreating {
                    track.home = None;
                } else if dist_sq(sq.x, sq.z, hq.0, hq.1) > 45.0 * 45.0 {
                    track.home = None;
                    c.home_stays += 1;
                    c.home_ticks += tick - since;
                    c.home_in += f64::from(fit);
                    c.home_out += f64::from(sq.hp_ratio());
                }
            }
            if tick.is_multiple_of(SIM_TICK_HZ as u64) {
                let went = dist_sq(track.was.0, track.was.1, sq.x, sq.z) > 0.5 * 0.5;
                track.was = (sq.x, sq.z);
                c.doing[kind_slot(sq.role)][occupation(world, sq, went)] += 1;
            }
            c.rack_weapons += fitted.saturating_sub(track.fitted);
            track.fitted = fitted;
            track.x = sq.x;
            track.z = sq.z;
            if sq.role.is_vehicle() {
                c.vehicle_ticks += 1;
                let max = sq.hp_per_model.max(1.0) * sq.max_models.max(1) as f32;
                let hp = sq.total_hp() / max;
                if hp < VEHICLE_LOW && !track.low {
                    track.low = true;
                    c.vehicle_low += 1;
                } else if hp >= VEHICLE_SAVED && track.low {
                    track.low = false;
                    c.vehicle_saved += 1;
                }
            }
        }
    }

    fn note_blasts(&mut self, world: &SimWorld) {
        // Grenades that went off since the last tick.
        let gone: Vec<u32> = self
            .blasts
            .keys()
            .copied()
            .filter(|id| !world.grenades.iter().any(|g| g.id == *id))
            .collect();
        for id in gone {
            let b = self.blasts.remove(&id).expect("listed");
            for sq in world
                .squads
                .values()
                .filter(|s| s.team != b.team && s.models > 0 && !s.role.is_vehicle())
            {
                let caught = sq.garrisoned_in.is_none() && man_within(sq, b.at, b.radius);
                let threatened = b.threatened.contains(&sq.id);
                if !(caught || threatened) {
                    continue;
                }
                if let Some(c) = self.players.get_mut(sq.owner as usize) {
                    c.blasts += 1;
                    c.blast_caught += u32::from(caught);
                    c.blast_threatened += u32::from(threatened);
                }
            }
        }
        // Shells and rockets are no grenades: nobody sees them coming in time.
        let thrown = |g: &&crate::ActiveGrenade| {
            use crate::GrenadePayload as P;
            !g.source_mortar && !matches!(g.payload, P::Shell { .. } | P::IncendiaryShell)
        };
        for g in world.grenades.iter().filter(thrown) {
            self.blasts.entry(g.id).or_insert_with(|| {
                let at = (g.target_x, g.target_z);
                let radius = g.payload.blast().0;
                BlastTrack {
                    team: g.owner_team,
                    at,
                    radius,
                    threatened: world
                        .squads
                        .values()
                        .filter(|s| {
                            s.team != g.owner_team
                                && s.models > 0
                                && !s.role.is_vehicle()
                                && s.garrisoned_in.is_none()
                                && man_within(s, at, radius)
                        })
                        .map(|s| s.id)
                        .collect(),
                }
            });
        }
    }

    fn note_fights(&mut self, world: &SimWorld, tick: u64) {
        for sq in world.squads.values() {
            if sq.models == 0 || sq.role.is_vehicle() || sq.boarded_in.is_some() {
                continue;
            }
            let Some(c) = self.players.get_mut(sq.owner as usize) else {
                continue;
            };
            for smoke in world.signal_smokes() {
                let enemy = world
                    .players
                    .get(smoke.owner as usize)
                    .is_some_and(|p| p.team != sq.team);
                if enemy && dist_sq(sq.x, sq.z, smoke.x, smoke.z) <= SMOKE_REACH_M.powi(2) {
                    c.smoke_ticks += 1;
                }
            }
            let fighting = !sq.retreating
                && sq
                    .last_combat_tick
                    .is_some_and(|t| tick.saturating_sub(t) <= FIGHT_TICKS);
            if !fighting {
                continue;
            }
            let covered = sq.garrisoned_in.is_some() || sq.cover != CoverLevel::Open;
            c.fight_ticks += 1;
            c.covered_ticks += u64::from(covered);
            if sq.cur_speed < 0.2 {
                c.fight_still_ticks += 1;
                c.covered_still_ticks += u64::from(covered);
            }
            if sq.origin_faction == Faction::British
                && matches!(sq.role, SquadRole::LineInfantry | SquadRole::Pioneer)
            {
                c.tommy_ticks += 1;
                c.tommy_covered += u64::from(covered);
            }
            let gun = matches!(sq.role, SquadRole::MachineGun | SquadRole::AtGun);
            if gun && sq.garrisoned_in.is_none() && sq.setup_progress >= 0.99 {
                let wants = |o: &&Squad| {
                    o.team != sq.team
                        && o.models > 0
                        && (sq.role != SquadRole::AtGun || o.role.is_vehicle())
                        && dist_sq(o.x, o.z, sq.x, sq.z) <= GUN_WATCH_M * GUN_WATCH_M
                        && world.is_point_visible_to_team(sq.team, o.x, o.z)
                };
                let nearest = world.squads.values().filter(wants).min_by(|a, b| {
                    dist_sq(a.x, a.z, sq.x, sq.z)
                        .total_cmp(&dist_sq(b.x, b.z, sq.x, sq.z))
                        .then(a.id.cmp(&b.id))
                });
                if let Some(o) = nearest {
                    let yaw = (o.x - sq.x).patan2(o.z - sq.z);
                    c.gun_ticks += 1;
                    c.gun_facing += u64::from(
                        wrap_angle(yaw - sq.facing_yaw).abs()
                            <= crate::crewed_weapon_half_arc(sq) + 0.05,
                    );
                }
            }
        }
    }
}

// ---- harness helpers --------------------------------------------------------------------------

/// Whether a vehicle that is back where a stuck window began has turned round on the way.
///
/// A scout car backing away from the enemy drove home nose first instead: 3.6 m forward,
/// 3.2 m back, and off, a three-point turn that took five seconds and passed its starting
/// spot the other way round. A hull that shuttles on the spot or circles a waypoint is back
/// there with the heading it had.
pub fn came_round(role: SquadRole, yaw_then: f32, yaw_now: f32) -> bool {
    role.is_vehicle() && wrap_angle(yaw_now - yaw_then).abs() >= std::f32::consts::FRAC_PI_2
}

/// Notices the order that sends a squad back the way it came. A stuck window begins anew
/// there, as it does at a retreat: a squad that crawls two metres forward and is called into
/// the cover behind it has made two walks, and stands under a metre from where it was.
///
/// That holds once in a window. A squad turned round again before it is over is sent to and
/// fro, and that is what the window is there to notice.
#[derive(Debug, Clone, Default)]
pub struct AboutTurn {
    goal: Option<(f32, f32)>,
    last: Option<u64>,
}

impl AboutTurn {
    /// Whether the window of `sq` begins anew at `tick`. To be asked every tick; `window` is
    /// its length in ticks.
    pub fn begins_anew(&mut self, sq: &Squad, tick: u64, window: u64) -> bool {
        let goal = sq.waypoints.last().copied().or(sq.target_pos);
        let before = std::mem::replace(&mut self.goal, goal);
        let (Some(a), Some(b)) = (before, goal) else {
            return false;
        };
        if (a.0 - sq.x) * (b.0 - sq.x) + (a.1 - sq.z) * (b.1 - sq.z) >= 0.0 {
            return false;
        }
        let again = self.last.is_some_and(|t| tick.saturating_sub(t) < window);
        self.last = Some(tick);
        !again
    }
}

/// Give a headless AI what every AI in the game has: the map's public terrain cover
/// ([`crate::TacticalAiController::with_map_cover`]). Without it an AI finds no cover at
/// all (BUG-482).
pub fn ai_with_terrain(
    ai: crate::TacticalAiController,
    world: &SimWorld,
) -> crate::TacticalAiController {
    let map = world.map();
    ai.with_map_cover(
        map.cover.clone(),
        map.info.playable_width,
        map.info.playable_height,
    )
}

/// Where a player stands: score, bank, points and every squad with its order. For
/// `poz2 gameplay-bench --watch`.
pub fn watch_lines(world: &SimWorld, player: PlayerId) -> Vec<String> {
    let Some(p) = world.players.get(player as usize) else {
        return Vec::new();
    };
    let team = p.team as usize & 1;
    let mut points: Vec<String> = world
        .points
        .iter()
        .map(|pt| {
            let kind = match pt.kind {
                crate::PointKind::Victory => "VP",
                crate::PointKind::Fuel => "FU",
                crate::PointKind::Munition => "MU",
                crate::PointKind::Strategic => "st",
            };
            let owner = match pt.owner_team {
                None => ".",
                Some(t) if t == p.team && world.is_sector_supplied(t, pt.sector_id) => "+",
                Some(t) if t == p.team => "x",
                Some(_) => "-",
            };
            format!("{owner}{kind}{}({:.0},{:.0})", pt.id, pt.x, pt.z)
        })
        .collect();
    points.sort();
    let mut out = vec![format!(
        "t={} {:.1} min VP {}/{} bank {:.0}/{:.0}/{:.0} pop {} points {}",
        world.tick,
        world.tick as f32 / (SIM_TICK_HZ as f32 * 60.0),
        world.team_vp[team],
        world.team_vp[1 - team],
        p.resources.manpower,
        p.resources.munitions,
        p.resources.fuel,
        p.popcap_used,
        points.join(" ")
    )];
    for sq in world
        .squads
        .values()
        .filter(|s| s.owner == player && s.models > 0)
    {
        let max = sq.hp_per_model.max(1.0) * sq.max_models.max(1) as f32;
        let near = world
            .squads
            .values()
            .filter(|o| o.team != sq.team && o.models > 0)
            .map(|o| dist_sq(o.x, o.z, sq.x, sq.z).sqrt())
            .fold(f32::INFINITY, f32::min);
        let goal = sq
            .target_pos
            .map_or(String::new(), |(x, z)| format!(" to ({x:.0},{z:.0})"));
        out.push(format!(
            "    {:<5} {:<13} {:<44} ({:>6.1},{:>6.1}) {}/{} {:>3.0}% sup {:.2} foe {:>4.0} m{}{}{} {:?}{goal}",
            sq.id,
            format!("{:?}", sq.role),
            sq.retail_squad,
            sq.x,
            sq.z,
            sq.models,
            sq.max_models,
            100.0 * sq.total_hp() / max,
            sq.suppression,
            near.min(999.0),
            if sq.retreating { " RETREAT" } else { "" },
            if sq.garrisoned_in.is_some() { " house" } else { "" },
            if sq.cover == CoverLevel::Open { "" } else { " cover" },
            sq.order,
        ));
    }
    out
}

/// Squad `id` as it stands, on one line: its centre and goal, then every man's way to his
/// slot and his last step in strides. For `poz2 movement-bench --trace`.
pub fn trace_line(world: &SimWorld, id: SquadId) -> Option<String> {
    let sq = world.squads.get(&id)?;
    let stride = (sq.speed * SIM_DT).max(0.05);
    let men: Vec<String> = (0..(sq.models as usize).min(sq.slot_offsets.len()))
        .map(|i| {
            let at = sq.slot_offsets[i];
            let goal = sq.slot_goal_offsets.get(i).copied().unwrap_or(at);
            let step = sq.gait.steps.get(i).copied().unwrap_or_default();
            format!(
                "{i}({:.1},{:.1})>({:.1},{:.1}) s{:.1}@{:.0}",
                sq.x + at.0,
                sq.z + at.1,
                sq.x + goal.0,
                sq.z + goal.1,
                len(step) / stride,
                step.0.patan2(step.1).to_degrees()
            )
        })
        .collect();
    // Who and what stands close enough to push it.
    let mut near: Vec<(f32, String)> = world
        .squads
        .values()
        .filter(|o| o.id != id && o.garrisoned_in.is_none() && o.boarded_in.is_none())
        .map(|o| {
            let d = len((o.x - sq.x, o.z - sq.z));
            let walks = if o.target_pos.is_some() {
                "walks"
            } else {
                "stands"
            };
            (
                d,
                format!("sq{} {:?} team {} {walks} {d:.1} m", o.id, o.role, o.team),
            )
        })
        .chain(world.structure_footprints().into_iter().map(|(x, z, r)| {
            let d = len((x - sq.x, z - sq.z)) - r;
            (d, format!("structure ({x:.1},{z:.1}) r{r:.1} {d:.1} m"))
        }))
        .filter(|(d, _)| *d < 4.0)
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut near: Vec<String> = near.into_iter().take(4).map(|n| n.1).collect();
    // What the next step of its centre runs into.
    if let Some((gx, gz)) = sq.target_pos {
        let (at, agent) = ((sq.x, sq.z), sq.nav_agent());
        let d = len((gx - at.0, gz - at.1)).max(1e-3);
        let to = (at.0 + (gx - at.0) / d * 0.5, at.1 + (gz - at.1) / d * 0.5);
        if world.nav.is_blocked_world_for(to.0, to.1, agent) {
            near.push(format!("ahead: closed ground for {agent:?}"));
        }
        if world.nav.foot_step_crosses_for(at, to, false) {
            near.push(format!("ahead: a wall for {agent:?}"));
        }
        if !world.nav.leg_clear_for(at, (gx, gz), agent) {
            let end = sq.waypoints.last().copied().unwrap_or((gx, gz));
            let plan = world.nav.find_path_for(at.0, at.1, end.0, end.1, agent);
            near.push(format!("leg not clear; a fresh plan: {plan:.1?}"));
        }
    }
    Some(format!(
        "t={} {:?} ({:.1},{:.1}) v{:.1} goal {:?} wp{} {} yaw {:.0} wedge {:?} | {} | {}",
        world.tick,
        sq.order,
        sq.x,
        sq.z,
        sq.cur_speed,
        sq.target_pos.map(|g| (g.0.round(), g.1.round())),
        sq.waypoints.len(),
        if sq.retreating { "retreat" } else { "" },
        sq.facing_yaw.to_degrees(),
        sq.gait.yaw.map(|y| y.to_degrees().round()),
        men.join(" "),
        near.join(", ")
    ))
}

/// What [`march_audit`] saw.
#[derive(Debug, Clone, Default)]
pub struct MarchReport {
    pub flow: FlowCounts,
    pub cases: Vec<FlowCase>,
    /// Orders that ran their course (a group order cuts off those that still run, and they do
    /// not count), and those of them whose squad stood within 6 m of the spot at the end.
    pub orders: u32,
    pub arrived: u32,
    /// Squads the stall guard caught running on the spot.
    pub bounced: u32,
    /// [`trace_line`]s, when the caller kept some.
    pub trace: Vec<String>,
}

/// Six squads of player 0 marching to and fro over the whole map for `ticks`, crossing each
/// other's way, with nobody to fight: the pure walking of the sim. Every eighth order sends
/// them all to one spot, the way a player moves a group, and every eleventh home.
pub fn march_audit(world: &mut SimWorld, ticks: u64, keep_cases: usize) -> MarchReport {
    march_audit_with(world, ticks, keep_cases, &mut |_| {})
}

/// [`march_audit`], showing the world to `after_tick` after every tick.
pub fn march_audit_with(
    world: &mut SimWorld,
    ticks: u64,
    keep_cases: usize,
    after_tick: &mut dyn FnMut(&SimWorld),
) -> MarchReport {
    use crate::{SimCommand, SquadRole as R};
    let own = 0;
    for p in &mut world.players {
        p.resources.manpower = 20_000.0;
        p.popcap_max = 500;
    }
    world.continue_after_victory = true;
    world.squads.clear();
    world.buildings.retain(|b| b.owner == own);
    let ids: Vec<SquadId> = [
        R::LineInfantry,
        R::LineInfantry,
        R::LineInfantry,
        R::Pioneer,
        R::MachineGun,
        R::EliteInfantry,
    ]
    .into_iter()
    .filter_map(|r| world.spawn_squad(own, r))
    .collect();
    let ground = world.playable_bounds_share(0.45);
    let mut goals: Vec<(f32, f32)> = world
        .points
        .iter()
        .map(|p| (p.x + 4.0, p.z + 3.0))
        .collect();
    let step = (world.map().cover.objects.len() / 24).max(1);
    goals.extend(
        world
            .map()
            .cover
            .objects
            .iter()
            .step_by(step)
            .map(|o| (o.x + o.normal_x * 1.5, o.z + o.normal_z * 1.5)),
    );
    let home = (world.players[0].hq_x, world.players[0].hq_z);
    let reach = world
        .nav_grid()
        .reach_from_for(home.0, home.1, crate::pathing::NavAgent::Infantry);
    goals.retain(|&(x, z)| {
        ground.contains(x, z)
            && !world.nav_grid().is_blocked_world(x, z)
            && reach.contains(x, z)
    });
    let mut out = MarchReport::default();
    if goals.is_empty() || ids.is_empty() {
        return out;
    }
    let mut probe = FlowProbe::keeping(keep_cases);
    let mut turn: Vec<usize> = (0..ids.len()).map(|i| i * 7).collect();
    // Ticks since each squad's last order, and ticks it has stood idle since.
    let mut age: Vec<u64> = vec![0; ids.len()];
    let mut stood: Vec<u64> = vec![0; ids.len()];
    let mut going: Vec<Option<(f32, f32)>> = vec![None; ids.len()];
    let until = world.tick + ticks;
    let mut round = 0usize;
    while world.tick < until {
        for (i, &id) in ids.iter().enumerate() {
            let Some(sq) = world.squads.get(&id) else {
                continue;
            };
            let idle = sq.target_pos.is_none() && sq.waypoints.is_empty() && !sq.retreating;
            age[i] += 1;
            stood[i] = if idle { stood[i] + 1 } else { 0 };
            // Stand three seconds, then move on; no leg takes longer than forty seconds.
            if stood[i] < 24 && age[i] < 40 * u64::from(SIM_TICK_HZ) {
                continue;
            }
            if let Some(g) = going[i].take() {
                out.orders += 1;
                out.arrived += u32::from(dist_sq(sq.x, sq.z, g.0, g.1) <= 36.0);
            }
            round += 1;
            (age[i], stood[i]) = (0, 0);
            turn[i] += 5;
            if round.is_multiple_of(11) {
                world.apply_commands(own, &[SimCommand::Retreat { squad_id: id }]);
                continue;
            }
            let g = goals[turn[i] % goals.len()];
            let group = round.is_multiple_of(8);
            for (k, &other) in ids.iter().enumerate() {
                if !(k == i || group) {
                    continue;
                }
                (age[k], stood[k]) = (0, 0);
                going[k] = Some(g);
                world.apply_commands(
                    own,
                    &[SimCommand::Move {
                        squad_id: other,
                        x: g.0,
                        z: g.1,
                        facing: None,
                    }],
                );
            }
        }
        world.step();
        probe.on_tick(world);
        after_tick(world);
    }
    out.flow = probe.counts;
    out.cases = probe.cases;
    out.bounced = world.m71.bounced;
    out
}

/// [`homecoming_audit`] sends squads home from a lattice this wide (m) up to
/// [`HOME_NEAR_M`] from the headquarters, and twice as wide up to [`HOME_FAR_M`].
const HOME_LATTICE_M: f32 = 2.0;
const HOME_NEAR_M: f32 = 40.0;
const HOME_FAR_M: f32 = 64.0;
/// ... this many at a time.
const HOME_WAVE: usize = 60;
/// A squad whose retreat ends this near its headquarters (m) is home (the last row of a
/// British base's muster yard, past its weapon racks, is 28 m out).
const HOME_M: f32 = 32.0;

/// What [`homecoming_audit`] saw.
#[derive(Debug, Clone, Default)]
pub struct HomecomingReport {
    /// Squads sent home, those that arrived, and those that took much longer than the way.
    pub tried: u32,
    pub home: u32,
    pub late: u32,
    /// The ones that did not arrive or were late: from where, and where they hung.
    pub cases: Vec<String>,
}

/// Rifle squads of `player` retreat home from everywhere in and round its base with nobody
/// to fight: does every one of them get there, and by a decent way? `share`: only every so
/// many-th spot (1 for all of them).
pub fn homecoming_audit(
    world: &mut SimWorld,
    player: crate::PlayerId,
    share: usize,
) -> HomecomingReport {
    use crate::{SimCommand, pathing::NavAgent};
    let mut out = HomecomingReport::default();
    let Some(p) = world.players.get_mut(player as usize) else {
        return out;
    };
    p.resources.manpower = 1e9;
    p.popcap_max = 5_000;
    let hq = (p.hq_x, p.hq_z);
    world.continue_after_victory = true;
    world.squads.clear();
    // The nav grid learns the base's footprints on the first tick.
    world.step();
    let reach = world
        .nav_grid()
        .reach_from_for(hq.0, hq.1, NavAgent::Infantry);
    let ground = world.playable_bounds_share(0.48);
    let discs = world.structure_footprints();
    let n = (HOME_FAR_M / HOME_LATTICE_M) as i32;
    let mut spots: Vec<(f32, f32)> = Vec::new();
    for iz in -n..=n {
        for ix in -n..=n {
            let (dx, dz) = (ix as f32 * HOME_LATTICE_M, iz as f32 * HOME_LATTICE_M);
            let far = dx.phypot(dz);
            if far > HOME_FAR_M || (far > HOME_NEAR_M && (ix % 2 != 0 || iz % 2 != 0)) {
                continue;
            }
            let (x, z) = (hq.0 + dx, hq.1 + dz);
            let clear = discs
                .iter()
                .all(|d| dist_sq(x, z, d.0, d.1) > (d.2 + 0.6).powi(2));
            if ground.contains(x, z)
                && clear
                && !world
                    .nav_grid()
                    .is_blocked_world_for(x, z, NavAgent::Infantry)
                && reach.contains(x, z)
                // A sliver behind a fence that nobody walks into.
                && world
                    .nav_grid()
                    .pocket_exit(x, z, NavAgent::Infantry)
                    .is_none()
            {
                spots.push((x, z));
            }
        }
    }
    let spots: Vec<(f32, f32)> = spots.into_iter().step_by(share.max(1)).collect();
    let waves = spots.len().div_ceil(HOME_WAVE);
    for wave in 0..waves {
        world.squads.clear();
        // (squad, from where, ticks its way home should take)
        let mut sent: Vec<(SquadId, (f32, f32), u64)> = Vec::new();
        // Neighbours on the lattice go in different waves.
        for &(x, z) in spots.iter().skip(wave).step_by(waves) {
            let Some(id) = world.spawn_squad(player, SquadRole::LineInfantry) else {
                continue;
            };
            let Some(sq) = world.squads.get_mut(&id) else {
                continue;
            };
            (sq.x, sq.z) = (x, z);
            sq.target_pos = None;
            sq.waypoints.clear();
            sent.push((id, (x, z), 0));
        }
        let start = world.tick;
        for (id, at, due) in &mut sent {
            world.apply_commands(player, &[SimCommand::Retreat { squad_id: *id }]);
            let Some(sq) = world.squads.get(id) else {
                continue;
            };
            let mut way = 0.0;
            let mut from = *at;
            for w in &sq.waypoints {
                way += dist_sq(from.0, from.1, w.0, w.1).sqrt();
                from = *w;
            }
            // Retail retreats at twice the walking pace; a second and a half to set off.
            *due = ((way / (sq.speed * 1.5) + 1.5) * crate::SIM_TICK_HZ as f32) as u64;
        }
        let longest = sent.iter().map(|s| s.2).max().unwrap_or(0);
        out.tried += sent.len() as u32;
        while !sent.is_empty() && world.tick - start < longest * 2 + 40 * u64::from(SIM_TICK_HZ) {
            world.step();
            let took = world.tick - start;
            sent.retain(|&(id, at, due)| {
                let Some(sq) = world.squads.get(&id) else {
                    return false;
                };
                if sq.retreating {
                    return true;
                }
                let left = dist_sq(sq.x, sq.z, hq.0, hq.1).sqrt();
                if left > HOME_M {
                    out.cases.push(format!(
                        "player {player} from ({:.1}, {:.1}): called off at ({:.1}, {:.1}), {left:.0} m from home",
                        at.0, at.1, sq.x, sq.z
                    ));
                    return false;
                }
                out.home += 1;
                if took > due * 2 + 2 * u64::from(SIM_TICK_HZ) {
                    out.late += 1;
                    out.cases.push(format!(
                        "player {player} from ({:.1}, {:.1}): {:.1} s for a way of {:.1} s",
                        at.0,
                        at.1,
                        took as f32 * SIM_DT,
                        due as f32 * SIM_DT
                    ));
                }
                false
            });
        }
        for (id, at, _) in sent {
            if let Some(sq) = world.squads.get(&id) {
                out.cases.push(format!(
                    "player {player} from ({:.1}, {:.1}): hangs at ({:.1}, {:.1})",
                    at.0, at.1, sq.x, sq.z
                ));
            }
        }
    }
    world.squads.clear();
    out
}

/// Raise everything `player`'s base can hold, as a match does: the US Forces and British
/// posts and racks on their pads, the other armies' buildings on the first sites their base
/// offers. The number of buildings that stand afterwards beside the headquarters.
pub fn raise_whole_base(world: &mut SimWorld, player: crate::PlayerId) -> usize {
    use crate::{BuildingTech, FactionTech, PlacedBuilding, TechUpgrade, building_max_hp};
    let Some(p) = world.players.get_mut(player as usize) else {
        return 0;
    };
    p.popcap_max = 5_000;
    p.resources.manpower = 1e9;
    let (faction, team) = (p.faction, p.team);
    match faction {
        Faction::UsForces => {
            for tech in [
                BuildingTech::UsfActivatePlatoon,
                BuildingTech::UsfActivateCompany,
                BuildingTech::UsfActivateBattalion,
            ] {
                world.raise_usf_post(player, tech);
            }
            if let Some(p) = world.players.get_mut(player as usize) {
                p.faction_techs.insert(FactionTech::UsfWeaponRacks);
            }
        }
        Faction::British => {
            for tech in [
                TechUpgrade::BritishPlatoonPost,
                TechUpgrade::BritishCompanyPost,
            ] {
                world.raise_british_post(player, tech);
            }
        }
        Faction::Soviet | Faction::Wehrmacht | Faction::Okw => {
            for kind in [
                BuildingKind::Barracks,
                BuildingKind::SupportDepot,
                BuildingKind::MotorPool,
                BuildingKind::TankDepot,
            ] {
                let Some((x, z)) = world.base_structure_site(player, kind) else {
                    continue;
                };
                let yaw = world.base_front(player);
                let max_hp = building_max_hp(kind);
                let id = world.next_building_id;
                world.next_building_id += 1;
                world.buildings.push(PlacedBuilding {
                    id,
                    owner: player,
                    team,
                    kind,
                    x,
                    z,
                    yaw,
                    hp: max_hp,
                    max_hp,
                    fire_cooldown: 0.0,
                    build_progress: 1.0,
                    build_time_secs: 0.0,
                    rally_point: None,
                    production_queue: Vec::new(),
                });
                world
                    .nav
                    .set_obstacle_disc(x, z, crate::building_obstacle_radius(kind), true);
            }
        }
    }
    world
        .buildings
        .iter()
        .filter(|b| {
            b.owner == player && !matches!(b.kind, BuildingKind::Hq | BuildingKind::BaseBunker)
        })
        .count()
}

/// Every unit an army trains, one squad of each at a time.
const TRAINED: [SquadRole; 13] = [
    SquadRole::Pioneer,
    SquadRole::LineInfantry,
    SquadRole::EliteInfantry,
    SquadRole::Sniper,
    SquadRole::ScoutVehicle,
    SquadRole::MachineGun,
    SquadRole::AtGun,
    SquadRole::Mortar,
    SquadRole::Halftrack,
    SquadRole::AssaultGun,
    SquadRole::LightTank,
    SquadRole::TankDestroyer,
    SquadRole::RocketArtillery,
];
/// A squad this far (m) from where it came out is out of its base's yard.
const OUT_M: f32 = 25.0;

/// A squad that comes in by road stands this near the wall of its building (m) when it is
/// there (a hull in a crowded base finds room to turn up to 18 m from the spot 2.4 m before
/// the door), and has this long for the way (s).
const ARRIVED_M: f32 = 20.5;
const BY_ROAD_SECS: u64 = 150;

/// Every player trains one `role` squad as in a match: its building's production step puts it
/// on the field. Returns each new squad with its building's place and radius.
fn train_one_each(world: &mut SimWorld, role: SquadRole) -> Vec<(SquadId, (f32, f32, f32))> {
    let mut from = Vec::new();
    for p in 0..world.players.len() {
        let kind = SimWorld::required_building_for_role(world.players[p].faction, role);
        let own = |world: &SimWorld, kind: BuildingKind| {
            world
                .buildings
                .iter()
                .position(|b| usize::from(b.owner) == p && b.kind == kind && b.is_complete())
        };
        if let Some(i) = own(world, kind).or_else(|| own(world, BuildingKind::Hq)) {
            let b = &mut world.buildings[i];
            b.production_queue.push(crate::ProductionItem {
                role,
                remaining_secs: 0.0,
                total_secs: 1.0,
                popcap: 0,
                variant: None,
                retail_sbps: None,
            });
            from.push((b.owner, (b.x, b.z, crate::building_obstacle_radius(b.kind))));
        }
    }
    let before = world.squads.clone();
    world.step();
    world
        .squads
        .values()
        .filter(|sq| !before.contains_key(&sq.id))
        .filter_map(|sq| {
            let b = from.iter().find(|(owner, _)| *owner == sq.owner)?;
            Some((sq.id, b.1))
        })
        .collect()
}

/// The squads that come in by road drive or walk to their building: do they all get there?
fn await_arrivals(
    world: &mut SimWorld,
    trained: &[(SquadId, (f32, f32, f32))],
    out: &mut HomecomingReport,
) {
    // A base may lie so near the frame that a hull is at its building before it takes orders.
    let off = |world: &SimWorld, id: SquadId, b: (f32, f32, f32)| {
        world.squads.get(&id).map(|sq| {
            if world.is_entering_battlefield(sq) {
                f32::MAX
            } else {
                dist_sq(sq.x, sq.z, b.0, b.1).sqrt() - b.2
            }
        })
    };
    let mut coming: Vec<(SquadId, (f32, f32, f32))> = trained
        .iter()
        .copied()
        .filter(|&(id, b)| off(world, id, b).is_some_and(|d| d > ARRIVED_M))
        .collect();
    out.tried += coming.len() as u32;
    let start = world.tick;
    while !coming.is_empty() && world.tick - start < BY_ROAD_SECS * u64::from(SIM_TICK_HZ) {
        world.step();
        coming.retain(|&(id, b)| {
            let there = off(world, id, b).is_none_or(|d| d <= ARRIVED_M);
            out.home += u32::from(there);
            !there
        });
    }
    for (id, b) in coming {
        if let Some(sq) = world.squads.get(&id) {
            out.cases.push(format!(
                "player {} {}: does not reach its building at ({:.1}, {:.1}): {}",
                sq.owner,
                sq.display_name,
                b.0,
                b.1,
                trace_line(world, id).unwrap_or_default()
            ));
        }
    }
}

/// BUG-497: one squad of every kind comes out of its building in every base, as the
/// production step puts it on the field, and is sent to the nearest objective: does each of
/// them get out, and by a decent way? Those that come in by road have to get to their
/// building first. The US Forces' officers too, who come with their posts. Call it with
/// nobody else on the field.
pub fn way_out_audit(world: &mut SimWorld) -> HomecomingReport {
    let mut out = HomecomingReport::default();
    world.continue_after_victory = true;
    let players = world.players.len();
    // The officers who came with the posts are the first wave.
    for wave in 0..=TRAINED.len() {
        let mut ids: Vec<SquadId> = Vec::new();
        if wave == 0 {
            ids.extend(world.squads.keys().copied());
        } else {
            world.squads.clear();
            for p in 0..players {
                world.players[p].popcap_used = 0;
            }
            let trained = train_one_each(world, TRAINED[wave - 1]);
            ids.extend(trained.iter().map(|t| t.0));
            await_arrivals(world, &trained, &mut out);
        }
        // They stand for a second, as in a match.
        for _ in 0..SIM_TICK_HZ {
            world.step();
        }
        let start = world.tick;
        /// Who was sent from where to where, and in how many ticks he should be out.
        type Sent = (SquadId, (f32, f32), (f32, f32), u64);
        let mut sent: Vec<Sent> = Vec::new();
        for id in ids {
            let Some(sq) = world.squads.get(&id) else {
                continue;
            };
            let at = (sq.x, sq.z);
            let reach = |p: &&crate::CapturePoint| {
                let d = dist_sq(p.x, p.z, at.0, at.1).sqrt();
                d > OUT_M + 10.0
            };
            let to = world
                .points
                .iter()
                .filter(reach)
                .min_by(|a, b| {
                    let d = |p: &crate::CapturePoint| dist_sq(p.x, p.z, at.0, at.1);
                    d(a).total_cmp(&d(b))
                })
                .map_or((0.0, 0.0), |p| (p.x, p.z));
            let owner = sq.owner;
            world.apply_commands(
                owner,
                &[crate::SimCommand::Move {
                    squad_id: id,
                    x: to.0,
                    z: to.1,
                    facing: None,
                }],
            );
            let Some(sq) = world.squads.get(&id) else {
                continue;
            };
            // The time it should take to be OUT_M away: the route up to there.
            let mut way = 0.0;
            let mut from = at;
            for w in sq.waypoints.iter().chain(sq.target_pos.iter()) {
                way += dist_sq(from.0, from.1, w.0, w.1).sqrt();
                from = *w;
                if dist_sq(from.0, from.1, at.0, at.1) >= OUT_M * OUT_M {
                    break;
                }
            }
            let due = ((way.max(OUT_M) / sq.speed.max(1.0) + 4.0) * SIM_TICK_HZ as f32) as u64;
            sent.push((id, at, to, due));
        }
        out.tried += sent.len() as u32;
        let longest = sent.iter().map(|s| s.3).max().unwrap_or(0);
        while !sent.is_empty() && world.tick - start < longest * 2 + 20 * u64::from(SIM_TICK_HZ) {
            world.step();
            let took = world.tick - start;
            sent.retain(|&(id, at, to, due)| {
                let Some(sq) = world.squads.get(&id) else {
                    return false;
                };
                let gone = dist_sq(sq.x, sq.z, at.0, at.1) >= OUT_M * OUT_M
                    || dist_sq(sq.x, sq.z, to.0, to.1) < 9.0;
                if !gone {
                    return true;
                }
                out.home += 1;
                if took > due * 2 {
                    out.late += 1;
                    out.cases.push(format!(
                        "player {} {}: from ({:.1}, {:.1}) {:.1} s for a way of {:.1} s",
                        sq.owner,
                        sq.display_name,
                        at.0,
                        at.1,
                        took as f32 * SIM_DT,
                        due as f32 * SIM_DT
                    ));
                }
                false
            });
        }
        for (id, at, to, _) in sent {
            if let Some(sq) = world.squads.get(&id) {
                out.cases.push(format!(
                    "player {} {}: from ({:.1}, {:.1}) to ({:.0}, {:.0}) hangs: {}",
                    sq.owner,
                    sq.display_name,
                    at.0,
                    at.1,
                    to.0,
                    to.1,
                    trace_line(world, id).unwrap_or_default()
                ));
            }
        }
    }
    world.squads.clear();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m85_flow_counts_add_up() {
        let mut a = FlowCounts {
            walk_ticks: 1000,
            reversals: 2,
            ..Default::default()
        };
        a.add(&FlowCounts {
            walk_ticks: 1000,
            reversals: 4,
            ..Default::default()
        });
        assert_eq!(a.walk_ticks, 2000);
        assert!((a.per_1000_walk(a.reversals) - 3.0).abs() < 1e-6);
    }

    #[test]
    fn m85_turns_are_measured_between_steps() {
        assert!(turn_between((0.0, 1.0), (0.0, -1.0)) > REVERSAL_RAD);
        assert!(turn_between((0.0, 1.0), (1.0, 0.0)) > SWERVE_RAD);
        assert!(turn_between((0.0, 1.0), (0.1, 1.0)) < SWERVE_RAD);
    }
}
