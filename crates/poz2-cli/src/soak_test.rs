//! `poz2 soak-test`: headless AI-vs-AI skirmishes across all five armies and five
//! official maps, with hard engineering invariants checked as the match runs.
//!
//! Every [`CHECK_EVERY_TICKS`] ticks (10 s of sim time) and at match end the harness checks
//! that no live squad has a NaN / infinite / out-of-bounds position, health or facing, that
//! each player's `popcap_used` equals the popcap of its live squads (walk-on arrivals are
//! live squads; queued production reserves its popcap separately and must fit beside it),
//! and that nobody floats a big manpower bank with almost no army. Every tick it watches for
//! squads that claim to be moving (`cur_speed > 0.35`) but make under 1 m of net progress
//! over 6 continuous seconds (stuck or "dancing" squads), and counts commander abilities.
//! At match end every army must have captured a point, reached tier 1 and trained combat
//! units, and dealt damage; the match must have kills and moving victory points.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::Instant;

use poz2_map::ScenarioMap;
use poz2_sim::match_play::match_metrics::{ai_with_terrain, came_round, AboutTurn};
use poz2_sim::{
    ArmyStatsDb, BuildingKind, Faction, FieldDefenseKind, MatchSetup, PlayerController,
    SIM_TICK_HZ, SimWorld, SquadRole, TacticalAiController,
};

/// The stuck window (ticks) of a squad whose speeds (m/s) were `speeds`, newest first:
/// [`STUCK_WINDOW_TICKS`], or as long as it took to cover [`STUCK_PACE_M`] at the pace it
/// made, up to [`STUCK_MAX_WINDOW_TICKS`]. `None` while the squad has not moved that long.
pub fn stuck_window_ticks(speeds: impl Iterator<Item = f32>) -> Option<usize> {
    let mut walked = 0.0;
    for (i, speed) in speeds.enumerate() {
        walked += speed / SIM_TICK_HZ as f32;
        let ticks = i + 1;
        if ticks >= STUCK_WINDOW_TICKS
            && (walked >= STUCK_PACE_M - 0.001 || ticks >= STUCK_MAX_WINDOW_TICKS)
        {
            return Some(ticks);
        }
    }
    None
}

/// Invariants are asserted every 80 ticks (10 s of sim time).
pub const CHECK_EVERY_TICKS: u64 = 80;
/// A squad "moving" faster than this (m/s) ...
pub const STUCK_SPEED_MPS: f32 = 0.35;
/// ... for this many continuous ticks (6 s) ...
pub const STUCK_WINDOW_TICKS: usize = 48;
/// ... while its net displacement stays under this (m) is stuck or dancing.
pub const STUCK_NET_M: f32 = 1.0;
/// ... and never strays further than this (m) from where the window began. A squad that
/// walks out and straight back (an order, then a retreat) is not stuck.
pub const STUCK_EXCURSION_M: f32 = 2.5;
/// Milestone 62: the window is at least long enough to cover this distance (m) at the pace
/// the squad is making. At walking pace 6 s is 18 m of walking; a squad crawling through
/// enemy barbed wire at 0.6 m/s covers 3.6 m in 6 s, and one turn on the way (walking up
/// to a sandbag row, then round it) left it under a metre from where the window began
/// without ever standing still. It gets 10 s; nothing gets more than
/// [`STUCK_MAX_WINDOW_TICKS`].
pub const STUCK_PACE_M: f32 = 6.0;
/// The longest stuck window (20 s).
pub const STUCK_MAX_WINDOW_TICKS: usize = 160;
/// Squads may stand this far outside the playable rectangle (walk-on entry lanes, m).
pub const BOUNDS_TOLERANCE_M: f32 = 4.0;
/// How far beyond the edge a squad still walking on may stand (retail walk-on lanes, m).
pub const WALK_ON_OUTSIDE_M: f32 = 16.0;
/// Floating more manpower than this ...
pub const FLOAT_MP_LIMIT: f32 = 1200.0;
/// ... while fielding fewer squads than this is an economy stall.
pub const FLOAT_MIN_SQUADS: usize = 3;

/// One soak scenario: an official map and the armies of each team.
#[derive(Debug, Clone)]
pub struct Scenario {
    pub name: &'static str,
    /// Scenario query handed to [`ScenarioMap::load_from_vfs`].
    pub query: &'static str,
    pub team0: Vec<Faction>,
    pub team1: Vec<Faction>,
}

impl Scenario {
    pub fn setup(&self, seed: u64) -> MatchSetup {
        let mut players: Vec<(u8, Faction)> = self.team0.iter().map(|&f| (0, f)).collect();
        players.extend(self.team1.iter().map(|&f| (1, f)));
        MatchSetup { seed, players }
    }

    pub fn label(&self) -> String {
        let side = |t: &[Faction]| t.iter().map(|f| short(*f)).collect::<Vec<_>>().join("+");
        format!("{} vs {}", side(&self.team0), side(&self.team1))
    }
}

/// The five official soak scenarios: every army, 1v1 to 4v4, open, hedgerow, urban and
/// winter terrain.
pub fn scenarios() -> Vec<Scenario> {
    use Faction::{British as Br, Okw, Soviet as Sov, UsForces as Us, Wehrmacht as Wer};
    vec![
        Scenario {
            name: "langres",
            query: "(2-4)_langres/langres",
            team0: vec![Sov],
            team1: vec![Wer],
        },
        Scenario {
            name: "minsk_pocket",
            query: "4p_minsk_pocket_frontline",
            team0: vec![Us, Br],
            team1: vec![Wer, Okw],
        },
        Scenario {
            name: "redball_express",
            query: "8p_redball_express",
            team0: vec![Sov, Us, Br, Sov],
            team1: vec![Wer, Okw, Wer, Okw],
        },
        Scenario {
            name: "city_17",
            query: "8p_coh2_city_17_spring_frontline",
            team0: vec![Sov, Us, Br, Us],
            team1: vec![Okw, Wer, Okw, Wer],
        },
        Scenario {
            name: "nordwind",
            query: "8p_nordwind",
            team0: vec![Br, Sov, Us, Br],
            team1: vec![Wer, Okw, Wer, Okw],
        },
    ]
}

/// Milestone 62: the extended soak. Seven more matches on the maps where the ranked-map
/// audit found the most ground trouble (bridges, fords, mud, fences), each with all five
/// armies spread differently over the seats. Meant for `--ai-level-t0/--ai-level-t1`
/// 15 to 20; `--extended` picks L18 vs L16 when no levels are given.
pub fn extended_scenarios() -> Vec<Scenario> {
    use Faction::{British as Br, Okw, Soviet as Sov, UsForces as Us, Wehrmacht as Wer};
    vec![
        Scenario {
            name: "x_redball_express",
            query: "8p_redball_express",
            team0: vec![Br, Us, Sov, Us],
            team1: vec![Okw, Okw, Wer, Wer],
        },
        Scenario {
            name: "x_steppes",
            query: "8p_coh2_thesteppes_frontline",
            team0: vec![Sov, Sov, Us, Br],
            team1: vec![Wer, Okw, Wer, Okw],
        },
        Scenario {
            name: "x_lienne_forest",
            query: "8p_lienne_forest",
            team0: vec![Us, Br, Br, Sov],
            team1: vec![Okw, Wer, Okw, Wer],
        },
        Scenario {
            name: "x_general_mud",
            query: "8p_general_mud",
            team0: vec![Br, Sov, Us, Sov],
            team1: vec![Wer, Wer, Okw, Okw],
        },
        Scenario {
            name: "x_city_17_winter",
            query: "8p_coh2_city_17_winter_battlefield",
            team0: vec![Us, Sov, Br, Br],
            team1: vec![Wer, Okw, Okw, Wer],
        },
        Scenario {
            name: "x_minsk_pocket",
            query: "4p_minsk_pocket_frontline",
            team0: vec![Sov, Br],
            team1: vec![Okw, Wer],
        },
        Scenario {
            name: "x_langres",
            query: "(2-4)_langres/langres",
            team0: vec![Us, Sov],
            team1: vec![Wer, Okw],
        },
    ]
}

/// A soak world. With the game archive at hand (`houses`) its houses are the retail
/// `hold_ext` buildings, as in the game client, and not the name heuristic's guesses
/// (Milestone 62: the soak used to play every match on houses the game never has).
pub fn soak_world(
    map: ScenarioMap,
    stats: ArmyStatsDb,
    setup: &MatchSetup,
    houses: Option<&poz2_vfs::Vfs>,
) -> SimWorld {
    let mut world = SimWorld::from_map_with_setup(map, stats, setup);
    if let Some(vfs) = houses {
        world.enrich_world_buildings_from_vfs(vfs);
        world.bake_house_nav();
    }
    world
}

fn short(f: Faction) -> &'static str {
    match f {
        Faction::Soviet => "SOV",
        Faction::Wehrmacht => "OST",
        Faction::UsForces => "USF",
        Faction::Okw => "OKW",
        Faction::British => "UKF",
    }
}

/// Tier a base building stands for (HQ and base bunkers are tier 0).
pub fn building_tier(kind: BuildingKind) -> u8 {
    match kind {
        BuildingKind::Hq | BuildingKind::BaseBunker => 0,
        BuildingKind::Barracks => 1,
        BuildingKind::SupportDepot => 2,
        BuildingKind::MotorPool => 3,
        BuildingKind::TankDepot => 4,
    }
}

/// What one player did over the match.
#[derive(Debug, Clone, Default)]
pub struct PlayerSoak {
    pub faction: Option<Faction>,
    pub max_tier: u8,
    pub structures: BTreeSet<u32>,
    pub defenses: BTreeSet<u32>,
    pub caches: BTreeSet<u32>,
    pub combat_trained: u32,
    pub commander_uses: u32,
    pub seen_squads: BTreeSet<u32>,
}

/// One invariant violation.
#[derive(Debug, Clone, PartialEq)]
pub struct Violation {
    pub tick: u64,
    pub kind: &'static str,
    pub detail: String,
}

/// Running invariant checker for one match. Read-only on the world, so running it never
/// changes the state hash.
#[derive(Debug, Default)]
pub struct SoakChecker {
    pub players: Vec<PlayerSoak>,
    pub violations: Vec<Violation>,
    /// Largest `|popcap_used - expected|` seen over the match.
    pub popcap_delta: u32,
    pub stuck: u32,
    /// Per squad: positions, speeds and headings of the window, already flagged, and whether it
    /// was retreating.
    #[allow(
        clippy::type_complexity,
        reason = "private scratch state, read in one place"
    )]
    tracks: BTreeMap<u32, (VecDeque<(f32, f32, f32, f32)>, bool, bool)>,
    /// Which squads an order has just sent back the way they came.
    turns: BTreeMap<u32, AboutTurn>,
    cooldowns: Vec<BTreeMap<String, f32>>,
    unlocks: Vec<usize>,
    /// How each big team stands across the front (Milestone 71, BUG-303).
    pub spread: [TeamSpread; 2],
    /// Every mine site seen: its team, and whether it was finished (Milestone 71, BUG-304).
    mines: BTreeMap<u32, (u8, bool)>,
}

/// A squad counts as out at the front when it stands this far from its own HQ (m).
pub const SPREAD_OUT_M: f32 = 45.0;
/// Squads within this of each other stand in one clump (m).
pub const SPREAD_CLUMP_M: f32 = 40.0;

/// How a team of three or four stands across the front, sampled every
/// [`CHECK_EVERY_TICKS`] after the first two minutes: in how many quarters of the front (cut
/// across the line between the two teams' bases) it has fighting squads, and what share of
/// them stands in the biggest clump.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TeamSpread {
    pub samples: u32,
    pub lanes: f32,
    pub clump: f32,
    /// Samples in which three or more players had a fighting squad in one clump.
    pub dogpiles: u32,
}

impl TeamSpread {
    fn sample(&mut self, world: &SimWorld, team: u8) {
        let mates = world.players.iter().filter(|p| p.team == team).count();
        if mates < 3 {
            return;
        }
        let centre = |own: bool| {
            let hqs: Vec<_> = world
                .players
                .iter()
                .filter(|p| (p.team == team) == own)
                .map(|p| (p.hq_x, p.hq_z))
                .collect();
            let n = hqs.len().max(1) as f32;
            (
                hqs.iter().map(|h| h.0).sum::<f32>() / n,
                hqs.iter().map(|h| h.1).sum::<f32>() / n,
            )
        };
        let (a, b) = (centre(true), centre(false));
        let l = (b.0 - a.0).hypot(b.1 - a.1).max(1.0);
        let (fx, fz) = ((b.0 - a.0) / l, (b.1 - a.1) / l);
        let across = |x: f32, z: f32| (z - a.1) * fx - (x - a.0) * fz;
        let (lo, hi) = world
            .points
            .iter()
            .map(|p| across(p.x, p.z))
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), v| {
                (lo.min(v), hi.max(v))
            });
        let out: Vec<(u8, f32, f32)> = world
            .squads
            .values()
            .filter(|s| {
                s.team == team && s.models > 0 && !s.retreating && s.role != SquadRole::Pioneer
            })
            .filter(|s| {
                let p = &world.players[s.owner as usize];
                (s.x - p.hq_x).hypot(s.z - p.hq_z) > SPREAD_OUT_M
            })
            .map(|s| (s.owner, s.x, s.z))
            .collect();
        if out.len() < 4 {
            return;
        }
        let quarters: BTreeSet<i32> = out
            .iter()
            .map(|&(_, x, z)| {
                ((across(x, z) - lo) / (hi - lo).max(1.0) * 4.0)
                    .floor()
                    .clamp(0.0, 3.0) as i32
            })
            .collect();
        let (mut biggest, mut owners) = (0usize, 0usize);
        for &(_, x, z) in &out {
            let clump: Vec<u8> = out
                .iter()
                .filter(|o| (o.1 - x).hypot(o.2 - z) <= SPREAD_CLUMP_M)
                .map(|o| o.0)
                .collect();
            biggest = biggest.max(clump.len());
            owners = owners.max(clump.iter().collect::<BTreeSet<_>>().len());
        }
        self.samples += 1;
        self.lanes += quarters.len() as f32;
        self.clump += biggest as f32 / out.len() as f32;
        self.dogpiles += u32::from(owners >= 3);
    }

    /// `(quarters held, share in the biggest clump, share of samples with three players in
    /// one clump)`, averaged; `None` for a small team.
    pub fn mean(&self) -> Option<(f32, f32, f32)> {
        let n = self.samples as f32;
        (self.samples > 0).then_some((self.lanes / n, self.clump / n, self.dogpiles as f32 / n))
    }
}

impl SoakChecker {
    pub fn new(world: &SimWorld) -> Self {
        let n = world.players.len();
        let mut c = Self {
            players: vec![PlayerSoak::default(); n],
            cooldowns: vec![BTreeMap::new(); n],
            unlocks: vec![0; n],
            ..Self::default()
        };
        for (i, p) in world.players.iter().enumerate() {
            c.players[i].faction = Some(p.faction);
        }
        // Starting squads are not "trained".
        for sq in world.squads.values() {
            if let Some(p) = c.players.get_mut(sq.owner as usize) {
                p.seen_squads.insert(sq.id);
            }
        }
        c
    }

    fn violate(&mut self, tick: u64, kind: &'static str, detail: String) {
        self.violations.push(Violation { tick, kind, detail });
    }

    /// Per-tick bookkeeping: stuck squads, commander ability uses, new squads.
    pub fn on_tick(&mut self, world: &SimWorld) {
        let tick = world.tick;
        // Stuck / dancing squads.
        let mut alive = BTreeSet::new();
        let mut stuck_now = Vec::new();
        for sq in world.squads.values() {
            alive.insert(sq.id);
            let track = self.tracks.entry(sq.id).or_default();
            // Milestone 85: an order that turns the squad round does what a retreat does.
            let turned = self.turns.entry(sq.id).or_default().begins_anew(
                sq,
                tick,
                STUCK_WINDOW_TICKS as u64,
            );
            let parked = sq.models == 0
                || sq.garrisoned_in.is_some()
                || sq.boarded_in.is_some()
                || sq.dodge_timer_secs > 0.0;
            if parked || sq.cur_speed <= STUCK_SPEED_MPS {
                track.0.clear();
                track.1 = false;
                continue;
            }
            // Milestone 62: a retreat turns the squad round. One crawling through enemy
            // wire at a fifth of its speed walks out under a metre and a half and back in
            // one window, which is two walks, not a dance on the spot.
            if track.2 != sq.retreating || turned {
                track.2 = sq.retreating;
                track.0.clear();
                track.1 = false;
            }
            track.0.push_back((sq.x, sq.z, sq.cur_speed, sq.facing_yaw));
            if track.0.len() > STUCK_MAX_WINDOW_TICKS + 1 {
                track.0.pop_front();
            }
            let window = stuck_window_ticks(track.0.iter().rev().map(|p| p.2))
                .filter(|w| track.0.len() > *w);
            if let Some(window) = window.filter(|_| !track.1) {
                let from = track.0.len() - 1 - window;
                let (x0, z0, _, yaw0) = track.0[from];
                let net = ((sq.x - x0).powi(2) + (sq.z - z0).powi(2)).sqrt();
                let roam = track
                    .0
                    .iter()
                    .skip(from)
                    .map(|&(x, z, _, _)| (x - x0).powi(2) + (z - z0).powi(2))
                    .fold(0.0f32, f32::max)
                    .sqrt();
                if net < STUCK_NET_M
                    && roam < STUCK_EXCURSION_M
                    && !came_round(sq.role, yaw0, sq.facing_yaw)
                {
                    track.1 = true;
                    stuck_now.push(format!(
                        "squad {} '{}' ({:?}, P{}) at ({:.1}, {:.1}) speed {:.2} m/s moved {:.2} m in {:.0} s, order {:?}, target {:?}, retreating {}",
                        sq.id,
                        sq.display_name,
                        sq.role,
                        sq.owner,
                        sq.x,
                        sq.z,
                        sq.cur_speed,
                        net,
                        window as f32 / SIM_TICK_HZ as f32,
                        sq.order,
                        sq.target_pos,
                        sq.retreating
                    ));
                }
            }
        }
        self.tracks.retain(|id, _| alive.contains(id));
        self.turns.retain(|id, _| alive.contains(id));
        for d in stuck_now {
            self.stuck += 1;
            self.violate(tick, "stuck", d);
        }

        for sq in world.squads.values() {
            let Some(p) = self.players.get_mut(sq.owner as usize) else {
                continue;
            };
            if p.seen_squads.insert(sq.id) && sq.role != SquadRole::Pioneer {
                p.combat_trained += 1;
            }
        }

        for d in world
            .field_defenses
            .iter()
            .filter(|d| d.kind.is_mine() && !d.destroyed)
        {
            self.mines.entry(d.id).or_insert((d.team, false)).1 |= d.build_progress >= 0.999;
        }

        // Commander abilities: a recharge timer that jumps up, or a new doctrine unlock.
        for (i, p) in world.players.iter().enumerate() {
            let mut now: BTreeMap<String, f32> = p
                .ability_cooldowns
                .iter()
                .map(|(k, v)| (format!("{k:?}"), *v))
                .collect();
            now.extend(p.doctrine_cooldowns.iter().map(|(k, v)| (k.clone(), *v)));
            let prev = &self.cooldowns[i];
            let fired = now
                .iter()
                .filter(|(k, v)| **v > prev.get(*k).copied().unwrap_or(0.0) + 0.5)
                .count() as u32;
            let unlocks = p.doctrine_unlocks.len();
            let bought = unlocks.saturating_sub(self.unlocks[i]) as u32;
            self.players[i].commander_uses += fired + bought;
            self.cooldowns[i] = now;
            self.unlocks[i] = unlocks;
        }
    }

    /// Mines each team began and finished.
    pub fn mine_counts(&self) -> [(u32, u32); 2] {
        let mut out = [(0, 0); 2];
        for &(team, done) in self.mines.values() {
            let t = &mut out[usize::from(team.min(1))];
            t.0 += 1;
            t.1 += u32::from(done);
        }
        out
    }

    /// The periodic invariants (every [`CHECK_EVERY_TICKS`] and at match end).
    pub fn checkpoint(&mut self, world: &SimWorld) {
        let tick = world.tick;
        if tick >= 120 * u64::from(SIM_TICK_HZ) {
            for team in 0..2u8 {
                self.spread[team as usize].sample(world, team);
            }
        }
        let hw = world.playable_width * 0.5 + BOUNDS_TOLERANCE_M;
        let hh = world.playable_height * 0.5 + BOUNDS_TOLERANCE_M;
        let mut found = Vec::new();
        for sq in world.squads.values() {
            if sq.models == 0 {
                continue;
            }
            let fields = [
                ("x", sq.x),
                ("z", sq.z),
                ("hp", sq.current_model_hp),
                ("facing_yaw", sq.facing_yaw),
                ("turret_yaw", sq.turret_yaw),
                ("cur_speed", sq.cur_speed),
            ];
            if let Some((name, v)) = fields.iter().find(|(_, v)| !v.is_finite()) {
                found.push((
                    "nan",
                    format!(
                        "squad {} '{}' P{} has non-finite {name} = {v}",
                        sq.id, sq.display_name, sq.owner
                    ),
                ));
                continue;
            }
            if sq.model_hps.iter().any(|h| !h.is_finite()) {
                found.push((
                    "nan",
                    format!(
                        "squad {} '{}' has a non-finite model hp",
                        sq.id, sq.display_name
                    ),
                ));
            }
            // Walk-on squads start up to 16 m beyond the edge and cross in.
            let extra = if world.squad_walking_on(sq.id) {
                WALK_ON_OUTSIDE_M
            } else {
                0.0
            };
            if sq.x.abs() > hw + extra || sq.z.abs() > hh + extra {
                found.push((
                    "out_of_bounds",
                    format!(
                        "squad {} '{}' ({:?}, P{}) at ({:.1}, {:.1}) outside +-({:.0}, {:.0})",
                        sq.id, sq.display_name, sq.role, sq.owner, sq.x, sq.z, hw, hh
                    ),
                ));
            }
        }

        for p in &world.players {
            let expected: u32 = world
                .squads
                .values()
                .filter(|s| s.owner == p.id)
                .map(|s| s.popcap)
                .sum();
            let queued: u32 = world
                .buildings
                .iter()
                .filter(|b| b.owner == p.id && b.hp > 0.0)
                .flat_map(|b| b.production_queue.iter())
                .map(|q| q.popcap)
                .sum();
            let delta = p.popcap_used.abs_diff(expected);
            self.popcap_delta = self.popcap_delta.max(delta);
            if delta != 0 {
                found.push((
                    "popcap",
                    format!(
                        "P{} {:?} popcap_used {} != live squads {} (queued {})",
                        p.id, p.faction, p.popcap_used, expected, queued
                    ),
                ));
            }
            let live = world
                .squads
                .values()
                .filter(|s| s.owner == p.id && s.models > 0)
                .count();
            if p.resources.manpower > FLOAT_MP_LIMIT && live < FLOAT_MIN_SQUADS {
                found.push((
                    "float",
                    format!(
                        "P{} {:?} floats {:.0} MP with only {live} squads",
                        p.id, p.faction, p.resources.manpower
                    ),
                ));
            }
            let tier = world
                .buildings
                .iter()
                .filter(|b| b.owner == p.id && b.is_complete())
                .map(|b| building_tier(b.kind))
                .max()
                .unwrap_or(0);
            let ps = &mut self.players[p.id as usize];
            ps.max_tier = ps.max_tier.max(tier);
            for b in world
                .buildings
                .iter()
                .filter(|b| b.owner == p.id && b.is_complete())
            {
                if building_tier(b.kind) > 0 {
                    ps.structures.insert(b.id);
                }
            }
            for d in world
                .field_defenses
                .iter()
                .filter(|d| d.owner == p.id && d.build_progress >= 0.999)
            {
                if matches!(
                    d.kind,
                    FieldDefenseKind::FuelCache | FieldDefenseKind::MunitionsCache
                ) {
                    ps.caches.insert(d.id);
                } else {
                    ps.defenses.insert(d.id);
                }
            }
        }
        for (kind, detail) in found {
            self.violate(tick, kind, detail);
        }
    }

    /// End-of-match progression checks: points, tech, combat units, damage, kills, VPs.
    pub fn finish(&mut self, world: &SimWorld, start_vp: [i32; 2]) {
        self.checkpoint(world);
        let tick = world.tick;
        let mut found = Vec::new();
        for p in &world.players {
            let ps = &self.players[p.id as usize];
            let ms = world
                .match_stats
                .players
                .get(p.id as usize)
                .cloned()
                .unwrap_or_default();
            let tag = format!("P{} {:?}", p.id, p.faction);
            if ms.captures == 0 {
                found.push(("no_capture", format!("{tag} never captured a point")));
            }
            if ps.max_tier < 1 {
                found.push(("tech_stall", format!("{tag} never reached tier 1")));
            }
            if ps.combat_trained == 0 {
                found.push(("tech_stall", format!("{tag} never trained a combat unit")));
            }
            if ms.damage_dealt <= 0.0 {
                found.push(("no_combat", format!("{tag} dealt no damage")));
            }
        }
        let kills: u32 = world
            .match_stats
            .players
            .iter()
            .map(|m| m.units_killed)
            .sum();
        if kills == 0 {
            found.push(("no_combat", "no squad died all match".to_string()));
        }
        if world.team_vp == start_vp {
            found.push(("no_combat", "victory points never ticked".to_string()));
        }
        for (kind, detail) in found {
            self.violate(tick, kind, detail);
        }
    }
}

/// Result of one scenario run.
#[derive(Debug, Clone)]
pub struct ScenarioReport {
    pub name: String,
    pub factions: String,
    pub ticks: u64,
    pub team_vp: [i32; 2],
    pub winner: Option<u8>,
    pub built: u32,
    pub lost: u32,
    pub tiers: Vec<u8>,
    pub structures: usize,
    pub caches: usize,
    pub commander_uses: u32,
    pub popcap_delta: u32,
    pub stuck: u32,
    pub hash: u64,
    pub hash_check: Option<u64>,
    pub violations: Vec<Violation>,
    pub per_player: Vec<String>,
    /// Mines each team began and finished.
    pub mines: [(u32, u32); 2],
    /// Squads the sim's stall guard stopped or freed before they counted as stuck.
    pub bounced: u32,
    /// How each team of three or four stood across the front.
    pub spread: [TeamSpread; 2],
    pub secs: f64,
}

impl ScenarioReport {
    pub fn passed(&self) -> bool {
        self.violations.is_empty() && self.hash_check.is_none_or(|h| h == self.hash)
    }
}

/// The soak's AIs: the classic caller-paced pair (`None`), or self-paced Milestone 45 AIs at
/// `levels[team]` (team 0, team 1).
pub fn soak_ais(world: &SimWorld, levels: Option<[u8; 2]>) -> Vec<TacticalAiController> {
    world
        .players
        .iter()
        .map(|p| match levels {
            Some(l) => TacticalAiController::new_with_level(p.id, l[(p.team as usize).min(1)]),
            None => {
                let i = p.id as usize;
                TacticalAiController::new(
                    format!("AI-{i}"),
                    if i.is_multiple_of(2) { 0.78 } else { 0.92 },
                )
            }
        })
        // BUG-482: every AI in the game knows the map's cover; the harness left it out, so
        // no headless AI ever took terrain cover.
        .map(|ai| ai_with_terrain(ai, world))
        .collect()
}

/// One decision round. Classic AIs think every 4 ticks; levelled AIs are asked every tick
/// and think on their own cadence (their reaction time). Every player only ever sends
/// commands built from its own fog-of-war observation.
pub fn drive_ais(world: &mut SimWorld, ais: &mut [TacticalAiController], levelled: bool) {
    if !levelled && !world.tick.is_multiple_of(4) {
        return;
    }
    let n = world.players.len();
    let mut all = Vec::with_capacity(n);
    for (pid, ai) in ais.iter_mut().enumerate().take(n) {
        if !ai.thinks_at(world.tick) {
            continue;
        }
        let obs = world.observe(pid as u8);
        all.push((pid as u8, ai.decide(&obs)));
    }
    // `SOAK_TRACE_CMDS=<squad id>` prints every order an AI gives that squad.
    let watch = std::env::var("SOAK_TRACE_CMDS")
        .ok()
        .and_then(|v| v.parse::<u32>().ok());
    // `SOAK_TRACE_PLAYER=<player id>` prints that player's capture and base-building orders, and every 100 s
    // where each of its squads stands and what it is doing.
    let player = std::env::var("SOAK_TRACE_PLAYER")
        .ok()
        .and_then(|v| v.parse::<u8>().ok());
    if let Some(p) = player.filter(|_| world.tick.is_multiple_of(800)) {
        for sq in world.squads.values().filter(|s| s.owner == p) {
            println!(
                "trace player t={} sq{} '{}' ({:.0},{:.0}) order {:?} tgt {:?} retreat {} garrison {:?} capturing {:?}",
                world.tick,
                sq.id,
                sq.display_name,
                sq.x,
                sq.z,
                sq.order,
                sq.target_pos,
                sq.retreating,
                sq.garrisoned_in,
                sq.capturing_point
            );
        }
    }
    for (pid, cmds) in all {
        if player == Some(pid) {
            for c in cmds.iter().filter(|c| {
                matches!(
                    c,
                    poz2_sim::SimCommand::Capture { .. }
                        | poz2_sim::SimCommand::BuildStructure { .. }
                )
            }) {
                println!("trace player t={} P{pid}: {c:?}", world.tick);
            }
        }
        if let Some(id) = watch {
            for c in cmds.iter().filter(|c| c.squad_id() == Some(id)) {
                println!("trace cmd t={} P{pid}: {c:?}", world.tick);
            }
        }
        world.apply_commands(pid, &cmds);
    }
}

/// Run one AI-vs-AI match with the checker attached. Returns the final state hash too.
// Used by the replay round-trip tests; the binary itself runs `run_match_levels`.
#[cfg_attr(not(test), allow(dead_code))]
pub fn run_match(
    map: ScenarioMap,
    stats: ArmyStatsDb,
    setup: &MatchSetup,
    ticks: u64,
    check: bool,
    trace: Option<(u32, u64, u64)>,
    dump: Option<(u8, u64)>,
) -> (SimWorld, Option<SoakChecker>) {
    run_match_levels(map, stats, setup, ticks, check, trace, dump, None, None)
}

/// [`run_match`] with Milestone 45 AI levels per team (`None`: the classic AIs).
#[allow(clippy::too_many_arguments)]
pub fn run_match_levels(
    map: ScenarioMap,
    stats: ArmyStatsDb,
    setup: &MatchSetup,
    ticks: u64,
    check: bool,
    trace: Option<(u32, u64, u64)>,
    dump: Option<(u8, u64)>,
    levels: Option<[u8; 2]>,
    houses: Option<&poz2_vfs::Vfs>,
) -> (SimWorld, Option<SoakChecker>) {
    let mut world = soak_world(map, stats, setup, houses);
    let mut ais = soak_ais(&world, levels);
    let start_vp = world.team_vp;
    let mut checker = check.then(|| SoakChecker::new(&world));
    for _ in 0..ticks {
        if world.winner_team.is_some() {
            break;
        }
        drive_ais(&mut world, &mut ais, levels.is_some());
        world.step();
        if let Some((sid, from, to)) = trace.filter(|_| check)
            && (from..=to).contains(&world.tick)
            && let Some(sq) = world.squads.get(&sid)
        {
            if world.tick == from {
                if let Some((tx, tz)) = sq.target_pos {
                    let line: String = (0..=20)
                        .map(|k| {
                            let f = k as f32 / 20.0;
                            let (x, z) = (sq.x + (tx - sq.x) * f, sq.z + (tz - sq.z) * f);
                            if world.nav_blocks_squad_at(sid, x, z) {
                                '#'
                            } else {
                                '.'
                            }
                        })
                        .collect();
                    println!("trace nav line to target: {line}");
                    println!("trace waypoints {:?}", sq.waypoints);
                    // Nav blocks round the squad (2 m cells, +x right, +z up; @ = squad).
                    for row in (-8..=8).rev() {
                        let line: String = (-8..=8)
                            .map(|col| {
                                let (x, z) = (sq.x + col as f32 * 2.0, sq.z + row as f32 * 2.0);
                                if row == 0 && col == 0 {
                                    '@'
                                } else if world.nav_blocks_squad_at(sid, x, z) {
                                    '#'
                                } else if !world.motion_probe(sid, x, z).1.is_empty() {
                                    'o'
                                } else {
                                    '.'
                                }
                            })
                            .collect();
                        println!("trace map {line}");
                    }
                    let goal = sq.waypoints.last().copied().unwrap_or((tx, tz));
                    println!(
                        "trace fresh path {:?} agent {:?}",
                        world.debug_path_for_squad(sid, goal.0, goal.1),
                        sq.nav_agent()
                    );
                    let d = ((tx - sq.x).powi(2) + (tz - sq.z).powi(2)).sqrt().max(1e-3);
                    let (fx, fz) = ((tx - sq.x) / d, (tz - sq.z) / d);
                    for (label, (px, pz)) in [
                        ("ahead", (sq.x + fx * 0.8, sq.z + fz * 0.8)),
                        ("left", (sq.x - fz * 0.8, sq.z + fx * 0.8)),
                        ("right", (sq.x + fz * 0.8, sq.z - fx * 0.8)),
                        ("here", (sq.x, sq.z)),
                    ] {
                        println!("trace probe {label}: {:?}", world.motion_probe(sid, px, pz));
                    }
                    for b in world.buildings.iter().filter(|b| b.owner == sq.owner) {
                        println!(
                            "trace reach building {} {:?}: {}",
                            b.id,
                            b.kind,
                            (0..16)
                                .filter(|k| {
                                    let a = *k as f32 * std::f32::consts::TAU / 16.0;
                                    let r = poz2_sim::building_obstacle_radius(b.kind) + 2.5;
                                    world.nav_squad_reaches(
                                        sid,
                                        b.x + a.cos() * r,
                                        b.z + a.sin() * r,
                                    )
                                })
                                .count()
                        );
                    }
                }
                let near = |x: f32, z: f32| (x - sq.x).powi(2) + (z - sq.z).powi(2) < 15.0 * 15.0;
                for d in world.field_defenses.iter().filter(|d| near(d.x, d.z)) {
                    println!(
                        "trace near: defense {} {:?} team {} at ({:.1}, {:.1}) destroyed {}",
                        d.id, d.kind, d.team, d.x, d.z, d.destroyed
                    );
                }
                for b in world.buildings.iter().filter(|b| near(b.x, b.z)) {
                    println!(
                        "trace near: building {} {:?} at ({:.1}, {:.1})",
                        b.id, b.kind, b.x, b.z
                    );
                }
                for r in world.building_rubbles.iter().filter(|r| near(r.x, r.z)) {
                    println!(
                        "trace near: rubble at ({:.1}, {:.1}) r {:.1} world {}",
                        r.x, r.z, r.radius, r.is_world_building
                    );
                }
                for d in world
                    .foot_keep_out_discs(sid)
                    .iter()
                    .filter(|d| near(d.0, d.1))
                {
                    println!(
                        "trace near: keep-out disc at ({:.1}, {:.1}) r {:.1}",
                        d.0, d.1, d.2
                    );
                }
                for fw in world
                    .nav_grid()
                    .foot_walls()
                    .iter()
                    .filter(|fw| (fw.x - sq.x).powi(2) + (fw.z - sq.z).powi(2) < 36.0)
                {
                    println!(
                        "trace near: wall {} at ({:.1}, {:.1}) along ({:.2}, {:.2}) half {:.2} x {:.2} vaultable {}",
                        fw.entity_id,
                        fw.x,
                        fw.z,
                        fw.tangent_x,
                        fw.tangent_z,
                        fw.half_len,
                        fw.half_depth,
                        fw.vaultable
                    );
                }
                for p in world.points.iter().filter(|p| near(p.x, p.z)) {
                    println!(
                        "trace near: point {} {:?} at ({:.1}, {:.1})",
                        p.id, p.kind, p.x, p.z
                    );
                }
                for o in world
                    .squads
                    .values()
                    .filter(|o| o.id != sid && near(o.x, o.z))
                {
                    println!(
                        "trace near: squad {} '{}' team {} at ({:.1}, {:.1}) garrisoned {:?}",
                        o.id, o.display_name, o.team, o.x, o.z, o.garrisoned_in
                    );
                }
                for b in world.buildings.iter().filter(|b| b.owner == sq.owner) {
                    println!(
                        "trace building {} {:?} at ({:.1}, {:.1}) progress {:.2} hp {:.0}",
                        b.id, b.kind, b.x, b.z, b.build_progress, b.hp
                    );
                }
                // The ground round it: `#` blocked, `w` in a wall piece's way, `+` ground
                // it can walk to, `.` open but out of reach; north (+z) on top.
                let (nav, agent) = (world.nav_grid(), sq.nav_agent());
                let reach = nav.reach_from_for(sq.x, sq.z, agent);
                for row in (-8..=8).rev() {
                    let line: String = (-12..=12)
                        .map(|col| {
                            let (x, z) = (sq.x + col as f32 * 2.0, sq.z + row as f32 * 2.0);
                            match () {
                                () if (row, col) == (0, 0) => 'S',
                                () if nav.is_blocked_world_for(x, z, agent) => '#',
                                () if nav.is_foot_wall_world(x, z) => 'w',
                                () if reach.contains(x, z) => '+',
                                () => '.',
                            }
                        })
                        .collect();
                    println!("trace ground {line}");
                }
                for wb in world
                    .world_buildings
                    .iter()
                    .filter(|wb| (wb.x - sq.x).powi(2) + (wb.z - sq.z).powi(2) < 40.0 * 40.0)
                {
                    println!(
                        "trace house {} at ({:.1}, {:.1}) r {:.1} half {:.1}x{:.1} destroyed {}",
                        wb.id, wb.x, wb.z, wb.radius, wb.half_w, wb.half_d, wb.destroyed
                    );
                }
            }
            let near: Vec<String> = world
                .squads
                .values()
                .filter(|o| {
                    o.id != sid
                        && o.models > 0
                        && o.garrisoned_in.is_none()
                        && o.boarded_in.is_none()
                        && (o.x - sq.x).powi(2) + (o.z - sq.z).powi(2) < 6.0 * 6.0
                })
                .map(|o| {
                    format!(
                        "sq{}@({:.1},{:.1}) P{} spd {:.1}",
                        o.id, o.x, o.z, o.owner, o.cur_speed
                    )
                })
                .collect();
            if !near.is_empty() {
                println!("trace near {}", near.join(", "));
            }
            if let Some((tx, tz)) = sq.target_pos {
                let nav = world.nav_grid();
                let (dx, dz) = (tx - sq.x, tz - sq.z);
                let d = (dx * dx + dz * dz).sqrt().max(1e-3);
                let step = sq.cur_speed.max(1.0) / SIM_TICK_HZ as f32;
                let n = (sq.x + dx / d * step, sq.z + dz / d * step);
                let agent = sq.nav_agent();
                println!(
                    "trace step: agent {agent:?} here blocked {} wall {}; next ({:.2},{:.2}) blocked {} wall {} crosses {} probe {:?}",
                    nav.is_blocked_world_for(sq.x, sq.z, agent),
                    nav.is_foot_wall_world(sq.x, sq.z),
                    n.0,
                    n.1,
                    nav.is_blocked_world_for(n.0, n.1, agent),
                    nav.is_foot_wall_world(n.0, n.1),
                    nav.foot_step_crosses((sq.x, sq.z), n),
                    world.motion_probe(sid, n.0, n.1),
                );
            }
            println!(
                "trace t={} sq{} ({:.2},{:.2}) spd {:.2} yaw {:.2} tgt {:?} wps {:?} order {:?} retreat {} setup {:.2} cover {:?} supp {:.2} dodge {:.1}",
                world.tick,
                sid,
                sq.x,
                sq.z,
                sq.cur_speed,
                sq.facing_yaw,
                sq.target_pos,
                sq.waypoints
                    .iter()
                    .map(|p| format!("({:.1},{:.1})", p.0, p.1))
                    .collect::<Vec<_>>()
                    .join(""),
                sq.order,
                sq.retreating,
                sq.setup_progress,
                sq.cover,
                sq.suppression,
                sq.dodge_timer_secs
            );
        }
        if let Some((pid, every)) = dump.filter(|_| check)
            && every > 0
            && world.tick.is_multiple_of(every)
        {
            let p = &world.players[pid as usize];
            println!(
                "dump t={} P{} {:?} MP {:.0} Mun {:.0} Fuel {:.0} CP {} cmdr {:?}/{:?} pop {}/{}",
                world.tick,
                pid,
                p.faction,
                p.resources.manpower,
                p.resources.munitions,
                p.resources.fuel,
                p.command_points,
                p.commander,
                p.active_retail_commander,
                p.popcap_used,
                p.popcap_max
            );
            for sq in world.squads.values().filter(|s| s.owner == pid) {
                println!(
                    "dump   sq{} {:?} '{}' ({:.0},{:.0}) hp {:.2} m{}/{} order {:?} tgt {:?} cap {:?} retreat {} garrison {:?}",
                    sq.id,
                    sq.role,
                    sq.display_name,
                    sq.x,
                    sq.z,
                    sq.hp_ratio(),
                    sq.models,
                    sq.max_models,
                    sq.order,
                    sq.target_pos,
                    sq.capturing_point,
                    sq.retreating,
                    sq.garrisoned_in
                );
            }
            for b in world.buildings.iter().filter(|b| b.owner == pid) {
                println!(
                    "dump   building {} {:?} progress {:.2} queue {}",
                    b.id,
                    b.kind,
                    b.build_progress,
                    b.production_queue.len()
                );
            }
        }
        if let Some(c) = checker.as_mut() {
            c.on_tick(&world);
            if world.tick.is_multiple_of(CHECK_EVERY_TICKS) {
                c.checkpoint(&world);
            }
        }
    }
    if let Some(c) = checker.as_mut() {
        c.finish(&world, start_vp);
    }
    (world, checker)
}

#[allow(clippy::too_many_arguments)]
pub fn run_scenario(
    sc: &Scenario,
    map: ScenarioMap,
    stats: ArmyStatsDb,
    ticks: u64,
    seed: u64,
    verify_determinism: bool,
    trace: Option<(u32, u64, u64)>,
    dump: Option<(u8, u64)>,
    levels: Option<[u8; 2]>,
    houses: Option<&poz2_vfs::Vfs>,
) -> ScenarioReport {
    let setup = sc.setup(seed);
    let start = Instant::now();
    let (hash_check, (world, checker)) = std::thread::scope(|s| {
        let second = verify_determinism.then(|| {
            let (m, st, setup) = (map.clone(), stats.clone(), setup.clone());
            s.spawn(move || {
                run_match_levels(m, st, &setup, ticks, false, None, None, levels, houses)
                    .0
                    .state_hash()
            })
        });
        let first = run_match_levels(map, stats, &setup, ticks, true, trace, dump, levels, houses);
        (
            second.map(|h| h.join().expect("determinism run panicked")),
            first,
        )
    });
    let secs = start.elapsed().as_secs_f64();
    let checker = checker.expect("checker");
    let per_player = world
        .players
        .iter()
        .map(|p| {
            let ps = &checker.players[p.id as usize];
            let ms = world.match_stats.players.get(p.id as usize).cloned().unwrap_or_default();
            format!(
                "    P{} {} T{}: squads {} (built {}, lost {}), tier T{}, structures {}, caches {}, defenses {}, cmdr {}, caps {}, dmg {:.0}, kills {}, MP {:.0} Mun {:.0} Fuel {:.0}, CP {}",
                p.id,
                short(p.faction),
                p.team,
                world.squads.values().filter(|s| s.owner == p.id).count(),
                p.squads_produced,
                p.squads_lost,
                ps.max_tier,
                ps.structures.len(),
                ps.caches.len(),
                ps.defenses.len(),
                ps.commander_uses,
                ms.captures,
                ms.damage_dealt,
                ms.units_killed,
                p.resources.manpower,
                p.resources.munitions,
                p.resources.fuel,
                p.command_points,
            )
        })
        .collect();
    ScenarioReport {
        name: sc.name.to_string(),
        factions: sc.label(),
        ticks: world.tick,
        team_vp: world.team_vp,
        winner: world.winner_team,
        built: world.players.iter().map(|p| p.squads_produced).sum(),
        lost: world.players.iter().map(|p| p.squads_lost).sum(),
        tiers: checker.players.iter().map(|p| p.max_tier).collect(),
        structures: checker.players.iter().map(|p| p.structures.len()).sum(),
        caches: checker.players.iter().map(|p| p.caches.len()).sum(),
        commander_uses: checker.players.iter().map(|p| p.commander_uses).sum(),
        popcap_delta: checker.popcap_delta,
        stuck: checker.stuck,
        hash: world.state_hash(),
        hash_check,
        mines: checker.mine_counts(),
        bounced: world.m71.bounced,
        violations: checker.violations,
        per_player,
        spread: checker.spread,
        secs,
    }
}

/// Print the per-scenario table, the per-player lines and the violations.
pub fn print_reports(reports: &[ScenarioReport], verbose: bool) {
    println!(
        "{:<16} {:<24} {:>5} {:>10} {:>11} {:<12} {:>5} {:>6} {:>5} {:>6} {:>5} {:<20} {:>6}",
        "map",
        "factions",
        "ticks",
        "VP",
        "built/lost",
        "tiers",
        "strct",
        "caches",
        "cmdr",
        "popcap",
        "stuck",
        "hash",
        "result"
    );
    for r in reports {
        let hash = match r.hash_check {
            Some(h) if h == r.hash => format!("{:#018x}", r.hash),
            Some(h) => format!("{:#x}!={:#x}", r.hash, h),
            None => format!("{:#018x}", r.hash),
        };
        println!(
            "{:<16} {:<24} {:>5} {:>10} {:>11} {:<12} {:>5} {:>6} {:>5} {:>6} {:>5} {:<20} {:>6}",
            r.name,
            r.factions,
            r.ticks,
            format!("{}/{}", r.team_vp[0], r.team_vp[1]),
            format!("{}/{}", r.built, r.lost),
            r.tiers
                .iter()
                .map(|t| t.to_string())
                .collect::<Vec<_>>()
                .join(""),
            r.structures,
            r.caches,
            r.commander_uses,
            r.popcap_delta,
            r.stuck,
            hash,
            if r.passed() { "PASS" } else { "FAIL" },
        );
    }
    for r in reports {
        println!(
            "\n== {} ({}) {:.1}s wall, winner {:?}",
            r.name, r.factions, r.secs, r.winner
        );
        if verbose || !r.passed() {
            for line in &r.per_player {
                println!("{line}");
            }
        }
        println!(
            "  mines T0 {} begun {} finished, T1 {} begun {} finished",
            r.mines[0].0, r.mines[0].1, r.mines[1].0, r.mines[1].1
        );
        println!(
            "  stall guard caught {} squads running on the spot",
            r.bounced
        );
        for (team, s) in r.spread.iter().enumerate() {
            if let Some((lanes, clump, dogpile)) = s.mean() {
                println!(
                    "  spread T{team}: {lanes:.2} of 4 quarters of the front held, biggest clump {:.0}% of the squads, three players in one clump {:.0}% of the time",
                    clump * 100.0,
                    dogpile * 100.0
                );
            }
        }
        if let Some(h) = r.hash_check {
            if h != r.hash {
                println!(
                    "  DETERMINISM FAIL: run1 {:#018x} != run2 {h:#018x}",
                    r.hash
                );
            } else {
                println!("  determinism PASS ({h:#018x})");
            }
        }
        let mut by_kind: BTreeMap<&str, Vec<&Violation>> = BTreeMap::new();
        for v in &r.violations {
            by_kind.entry(v.kind).or_default().push(v);
        }
        for (kind, list) in by_kind {
            println!("  {kind}: {} violation(s)", list.len());
            for v in list.iter().take(if verbose { 40 } else { 6 }) {
                println!(
                    "    t={:>5} ({:>5.1}s) {}",
                    v.tick,
                    v.tick as f32 / SIM_TICK_HZ as f32,
                    v.detail
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// Milestone 45: headless level-vs-level AI tournament (`poz2 ai-bench`).

/// Parse `sov:ost,usf:okw` into 1v1 army pairs.
pub fn parse_matchups(text: &str) -> Result<Vec<(Faction, Faction)>, String> {
    let army = |code: &str| -> Result<Faction, String> {
        match code.trim().to_ascii_lowercase().as_str() {
            "sov" | "soviet" => Ok(Faction::Soviet),
            "ost" | "wehr" | "wehrmacht" => Ok(Faction::Wehrmacht),
            "usf" | "us" => Ok(Faction::UsForces),
            "okw" => Ok(Faction::Okw),
            "ukf" | "brit" | "british" => Ok(Faction::British),
            other => Err(format!("unknown army {other:?} (sov, ost, usf, okw, ukf)")),
        }
    };
    text.split(',')
        .filter(|p| !p.trim().is_empty())
        .map(|pair| {
            let (a, b) = pair
                .split_once(':')
                .ok_or_else(|| format!("matchup {pair:?} is not a:b"))?;
            Ok((army(a)?, army(b)?))
        })
        .collect()
}

/// One level-vs-level match result.
#[derive(Debug, Clone)]
pub struct BenchMatch {
    pub matchup: String,
    pub seed: u64,
    /// Level of team 0 and team 1.
    pub levels: [u8; 2],
    /// Army of team 0 and team 1.
    pub armies: [Faction; 2],
    pub ticks: u64,
    pub team_vp: [i32; 2],
    /// Decided by the sim (VP to zero), else the VP lead at time-out; `None` on an exact tie.
    pub winner: Option<u8>,
    pub decisive: bool,
    pub built: [u32; 2],
    pub lost: [u32; 2],
    pub kills: [u32; 2],
    pub damage: [f32; 2],
    /// First tick each player fielded a tank, tank destroyer or assault gun.
    pub first_armor: Vec<(u8, Faction, Option<u64>)>,
    pub resources_start: Vec<(f32, f32, f32)>,
    pub hash: u64,
    pub hash_check: Option<u64>,
    pub secs: f64,
}

impl BenchMatch {
    /// Level of the winner, if any.
    pub fn winning_level(&self) -> Option<u8> {
        self.winner.map(|t| self.levels[t as usize])
    }
}

/// Play `team0` vs `team1` (one army each) on `map` with levels `levels`, fully headless.
pub fn run_level_match(
    map: ScenarioMap,
    stats: ArmyStatsDb,
    armies: (Faction, Faction),
    levels: [u8; 2],
    seed: u64,
    ticks: u64,
) -> (BenchMatch, SimWorld) {
    run_level_match_dump(map, stats, armies, levels, seed, ticks, None)
}

/// [`run_level_match`], printing one player's economy, buildings and army every
/// `every` ticks when `dump` is `Some((player, every))`.
pub fn run_level_match_dump(
    map: ScenarioMap,
    stats: ArmyStatsDb,
    armies: (Faction, Faction),
    levels: [u8; 2],
    seed: u64,
    ticks: u64,
    dump: Option<(u8, u64)>,
) -> (BenchMatch, SimWorld) {
    let setup = MatchSetup {
        seed,
        players: vec![(0, armies.0), (1, armies.1)],
    };
    let start = Instant::now();
    let mut world = SimWorld::from_map_with_setup(map, stats, &setup);
    let resources_start = world
        .players
        .iter()
        .map(|p| {
            (
                p.resources.manpower,
                p.resources.munitions,
                p.resources.fuel,
            )
        })
        .collect();
    let mut ais = soak_ais(&world, Some(levels));
    let mut first_armor: Vec<Option<u64>> = vec![None; world.players.len()];
    for _ in 0..ticks {
        if world.winner_team.is_some() {
            break;
        }
        drive_ais(&mut world, &mut ais, true);
        world.step();
        if let Some((pid, every)) = dump
            && every > 0
            && world.tick.is_multiple_of(every)
        {
            let p = &world.players[pid as usize];
            let roles: BTreeMap<String, usize> = world
                .squads
                .values()
                .filter(|s| s.owner == pid)
                .fold(BTreeMap::new(), |mut m, s| {
                    *m.entry(format!("{:?}", s.role)).or_default() += 1;
                    m
                });
            let built: Vec<String> = world
                .buildings
                .iter()
                .filter(|b| b.owner == pid)
                .map(|b| format!("{:?}{}", b.kind, if b.is_complete() { "" } else { "*" }))
                .collect();
            let queue: Vec<String> = world
                .buildings
                .iter()
                .filter(|b| b.owner == pid)
                .flat_map(|b| b.production_queue.iter().map(|q| format!("{:?}", q.role)))
                .collect();
            let held = |t: u8| {
                world
                    .points
                    .iter()
                    .filter(|pt| pt.owner_team == Some(t))
                    .count()
            };
            let vps: String = world
                .points
                .iter()
                .filter(|pt| pt.kind == poz2_sim::PointKind::Victory)
                .map(|pt| {
                    pt.owner_team
                        .map_or('-', |t| if t == 0 { 'A' } else { 'B' })
                })
                .collect();
            println!(
                "dump {:>5.1} min P{pid} {:?} MP {:.0} Mun {:.0} Fuel {:.0} pop {}/{} VP {:?} pts {}/{} vps {vps} techs {:?} | {:?} | {built:?} | queue {queue:?}",
                world.tick as f64 / f64::from(SIM_TICK_HZ) / 60.0,
                p.faction,
                p.resources.manpower,
                p.resources.munitions,
                p.resources.fuel,
                p.popcap_used,
                p.popcap_max,
                world.team_vp,
                held(0),
                held(1),
                p.faction_techs,
                roles,
            );
        }
        if world.tick.is_multiple_of(u64::from(SIM_TICK_HZ)) {
            for s in world.squads.values() {
                let armor = matches!(
                    s.role,
                    SquadRole::LightTank | SquadRole::TankDestroyer | SquadRole::AssaultGun
                );
                if armor && s.models > 0 {
                    let slot = &mut first_armor[s.owner as usize];
                    if slot.is_none() {
                        *slot = Some(world.tick);
                    }
                }
            }
        }
    }
    let ms = |t: u8| {
        world
            .players
            .iter()
            .filter(|p| p.team == t)
            .map(|p| {
                world
                    .match_stats
                    .players
                    .get(p.id as usize)
                    .cloned()
                    .unwrap_or_default()
            })
            .fold((0u32, 0.0f32), |acc, m| {
                (acc.0 + m.units_killed, acc.1 + m.damage_dealt)
            })
    };
    let team_sum = |t: u8, f: &dyn Fn(&poz2_sim::PlayerState) -> u32| -> u32 {
        world.players.iter().filter(|p| p.team == t).map(f).sum()
    };
    let (k0, d0) = ms(0);
    let (k1, d1) = ms(1);
    let decisive = world.winner_team.is_some();
    let winner = world
        .winner_team
        .or(match world.team_vp[0].cmp(&world.team_vp[1]) {
            std::cmp::Ordering::Greater => Some(0),
            std::cmp::Ordering::Less => Some(1),
            std::cmp::Ordering::Equal => None,
        });
    let report = BenchMatch {
        matchup: format!("{} vs {}", short(armies.0), short(armies.1)),
        seed,
        levels,
        armies: [armies.0, armies.1],
        ticks: world.tick,
        team_vp: world.team_vp,
        winner,
        decisive,
        built: [
            team_sum(0, &|p| p.squads_produced),
            team_sum(1, &|p| p.squads_produced),
        ],
        lost: [
            team_sum(0, &|p| p.squads_lost),
            team_sum(1, &|p| p.squads_lost),
        ],
        kills: [k0, k1],
        damage: [d0, d1],
        first_armor: world
            .players
            .iter()
            .map(|p| (p.id, p.faction, first_armor[p.id as usize]))
            .collect(),
        resources_start,
        hash: world.state_hash(),
        hash_check: None,
        secs: start.elapsed().as_secs_f64(),
    };
    (report, world)
}

/// Print one bench match line.
pub fn describe_bench(m: &BenchMatch) -> String {
    let armor = m
        .first_armor
        .iter()
        .map(|(pid, f, t)| {
            let when = t.map_or("none".to_string(), |t| {
                format!("{:.1} min", t as f64 / f64::from(SIM_TICK_HZ) / 60.0)
            });
            format!("P{pid} {} first armor {when}", short(*f))
        })
        .collect::<Vec<_>>()
        .join(", ");
    let det = match m.hash_check {
        Some(h) if h == m.hash => " det OK",
        Some(_) => " DET FAIL",
        None => "",
    };
    format!(
        "{:<11} seed {:<4} L{:>2} vs L{:>2}: VP {:>3}/{:<3} winner {} ({}) {:.1} min | built {}/{} lost {}/{} kills {}/{} dmg {:.0}/{:.0} | {armor}{det} [{:.1}s]",
        m.matchup,
        m.seed,
        m.levels[0],
        m.levels[1],
        m.team_vp[0],
        m.team_vp[1],
        m.winner.map_or("draw".to_string(), |t| format!(
            "T{t} (L{})",
            m.levels[t as usize]
        )),
        if m.decisive { "VP 0" } else { "time" },
        m.ticks as f64 / f64::from(SIM_TICK_HZ) / 60.0,
        m.built[0],
        m.built[1],
        m.lost[0],
        m.lost[1],
        m.kills[0],
        m.kills[1],
        m.damage[0],
        m.damage[1],
        m.secs,
    )
}

/// Win tally of `level_a` over `level_b` across `matches`: `(a wins, b wins, draws)`.
pub fn tally(matches: &[BenchMatch], level_a: u8, level_b: u8) -> (usize, usize, usize) {
    let mut out = (0, 0, 0);
    for m in matches {
        match m.winning_level() {
            Some(l) if l == level_a && l != level_b => out.0 += 1,
            Some(l) if l == level_b && l != level_a => out.1 += 1,
            _ => out.2 += 1,
        }
    }
    out
}

/// Mirror-level tally (BUG-024): when both sides play the same level a tally by level says
/// nothing, so wins are counted by map side and by army instead.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MirrorTally {
    /// Wins of team 0 and team 1 (the map side).
    pub side_wins: [usize; 2],
    pub draws: usize,
    /// `(army, wins, matches played)` in first-seen order.
    pub armies: Vec<(Faction, usize, usize)>,
}

/// Count `matches` by winning side and by winning army (see [`MirrorTally`]).
pub fn mirror_tally(matches: &[BenchMatch]) -> MirrorTally {
    let mut out = MirrorTally::default();
    for m in matches {
        for (side, army) in m.armies.iter().enumerate() {
            let won = m.winner == Some(side as u8);
            match out.armies.iter_mut().find(|(f, _, _)| f == army) {
                Some(row) => {
                    row.1 += usize::from(won);
                    // A mirror army match (OKW vs OKW) is one match for that army, not two.
                    row.2 += usize::from(side == 0 || m.armies[0] != m.armies[1]);
                }
                None => out.armies.push((*army, usize::from(won), 1)),
            }
        }
        match m.winner {
            Some(t) => out.side_wins[usize::from(t.min(1))] += 1,
            None => out.draws += 1,
        }
    }
    out
}

/// The bench's closing win line: by level when the levels differ, by side and army when
/// both sides play the same level (BUG-024).
pub fn bench_win_summary(matches: &[BenchMatch], level_a: u8, level_b: u8) -> String {
    if level_a != level_b {
        let (wa, wb, draws) = tally(matches, level_a, level_b);
        return format!(
            "L{level_a} won {wa}, L{level_b} won {wb}, draws {draws} of {}",
            matches.len()
        );
    }
    let t = mirror_tally(matches);
    let armies = t
        .armies
        .iter()
        .map(|(f, wins, played)| format!("{} {wins}/{played}", short(*f)))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "L{level_a} mirror: team 0 won {}, team 1 won {}, draws {} of {}; wins by army: {armies}",
        t.side_wins[0],
        t.side_wins[1],
        t.draws,
        matches.len()
    )
}

/// The bench's jobs: every matchup and seed twice so only the level (or, in a mirror-level
/// run, only the map side) differs between the two. A mirror-level, mirror-army matchup
/// would repeat the identical match, so it runs once.
pub fn bench_jobs(
    pairs: &[(Faction, Faction)],
    level_a: u8,
    level_b: u8,
    seed: u64,
    seeds: u64,
) -> Vec<((Faction, Faction), [u8; 2], u64)> {
    let mut jobs = Vec::new();
    for &(a, b) in pairs {
        for k in 0..seeds.max(1) {
            jobs.push(((a, b), [level_a, level_b], seed + k));
            if level_a != level_b {
                jobs.push(((a, b), [level_b, level_a], seed + k));
            } else if a != b {
                jobs.push(((b, a), [level_a, level_b], seed + k));
            }
        }
    }
    jobs
}

/// Zero-cheat audit: every player of every match started with identical resources.
/// Every army started with the same manpower, munitions and fuel in every match, at every
/// level and on either side: the levels differ only in how they play (zero resource cheats).
pub fn identical_starts(matches: &[BenchMatch]) -> bool {
    let mut seen: Vec<(Faction, (f32, f32, f32))> = Vec::new();
    for m in matches {
        for ((_, faction, _), start) in m.first_armor.iter().zip(&m.resources_start) {
            match seen.iter().find(|(f, _)| f == faction) {
                Some((_, first)) if first != start => return false,
                Some(_) => {}
                None => seen.push((*faction, *start)),
            }
        }
    }
    true
}

#[cfg(test)]
mod bench_tests {
    use super::*;
    use poz2_sim::AiLevel;

    #[test]
    fn matchups_parse_every_army_code() {
        let pairs = parse_matchups("sov:ost, usf:okw,ukf:wehr").unwrap();
        assert_eq!(
            pairs,
            vec![
                (Faction::Soviet, Faction::Wehrmacht),
                (Faction::UsForces, Faction::Okw),
                (Faction::British, Faction::Wehrmacht)
            ]
        );
        assert!(parse_matchups("sov-ost").is_err());
        assert!(parse_matchups("sov:xyz").is_err());
    }

    #[test]
    fn a_levelled_match_on_the_tiny_map_is_deterministic_and_starts_even() {
        let run = || {
            run_level_match(
                tests::tiny_map(),
                ArmyStatsDb::defaults(),
                (Faction::Soviet, Faction::Wehrmacht),
                [20, 1],
                7,
                480,
            )
            .0
        };
        let a = run();
        let b = run();
        assert_eq!(a.hash, b.hash, "same seed and levels must end identically");
        assert!(
            identical_starts(std::slice::from_ref(&a)),
            "{:?}",
            a.resources_start
        );
        assert_eq!(a.levels, [20, 1]);
        assert!(tally(&[a], 20, 1).0 + tally(&[b], 20, 1).0 <= 2);
    }

    fn bench(armies: [Faction; 2], levels: [u8; 2], winner: Option<u8>) -> BenchMatch {
        BenchMatch {
            matchup: format!("{} vs {}", short(armies[0]), short(armies[1])),
            seed: 1,
            levels,
            armies,
            ticks: 0,
            team_vp: [0, 0],
            winner,
            decisive: false,
            built: [0; 2],
            lost: [0; 2],
            kills: [0; 2],
            damage: [0.0; 2],
            first_armor: Vec::new(),
            resources_start: Vec::new(),
            hash: 0,
            hash_check: None,
            secs: 0.0,
        }
    }

    /// BUG-024: a mirror-level run used to print "L20 won 0, L20 won 0, draws N".
    #[test]
    fn bug024_a_mirror_level_bench_tallies_by_side_and_army() {
        use Faction::{Okw, Soviet};
        let ms = [
            bench([Soviet, Okw], [20, 20], Some(0)),
            bench([Okw, Soviet], [20, 20], Some(1)),
            bench([Soviet, Okw], [20, 20], Some(1)),
            bench([Okw, Okw], [20, 20], None),
        ];
        // The old tally: nothing but draws.
        assert_eq!(tally(&ms, 20, 20), (0, 0, 4));
        let t = mirror_tally(&ms);
        assert_eq!((t.side_wins, t.draws), ([1, 2], 1));
        assert_eq!(t.armies, vec![(Soviet, 2, 3), (Okw, 1, 4)]);
        let line = bench_win_summary(&ms, 20, 20);
        assert_eq!(
            line,
            "L20 mirror: team 0 won 1, team 1 won 2, draws 1 of 4; wins by army: SOV 2/3, OKW 1/4"
        );
        // Different levels keep the by-level line.
        let ms = [
            bench([Soviet, Okw], [20, 5], Some(0)),
            bench([Soviet, Okw], [5, 20], Some(0)),
        ];
        assert_eq!(
            bench_win_summary(&ms, 20, 5),
            "L20 won 1, L5 won 1, draws 0 of 2"
        );
    }

    #[test]
    fn bug024_mirror_level_jobs_swap_sides_instead_of_repeating_the_match() {
        use Faction::{Okw, Soviet};
        let jobs = bench_jobs(&[(Soviet, Okw), (Okw, Okw)], 20, 20, 42, 2);
        assert_eq!(
            jobs,
            vec![
                ((Soviet, Okw), [20, 20], 42),
                ((Okw, Soviet), [20, 20], 42),
                ((Soviet, Okw), [20, 20], 43),
                ((Okw, Soviet), [20, 20], 43),
                ((Okw, Okw), [20, 20], 42),
                ((Okw, Okw), [20, 20], 43),
            ]
        );
        let jobs = bench_jobs(&[(Soviet, Okw)], 20, 5, 7, 1);
        assert_eq!(
            jobs,
            vec![((Soviet, Okw), [20, 5], 7), ((Soviet, Okw), [5, 20], 7)]
        );
    }

    #[test]
    fn levelled_soak_ais_pace_themselves() {
        let world = SimWorld::from_map_with_setup(
            tests::tiny_map(),
            ArmyStatsDb::defaults(),
            &MatchSetup {
                seed: 3,
                players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
            },
        );
        let ais = soak_ais(&world, Some([20, 1]));
        assert_eq!(ais[0].level(), AiLevel::new(20));
        assert_eq!(ais[1].level(), AiLevel::new(1));
        let classic = soak_ais(&world, None);
        assert!(classic.iter().all(|a| a.thinks_at(1) && a.thinks_at(2)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use poz2_map::{CoverGrid, Heightfield, MapPoint, ScenarioInfo};

    pub(super) fn tiny_map() -> ScenarioMap {
        let pt = |x: f32, y: f32, owner_id: i32, ebp: &str| MapPoint {
            x,
            y,
            owner_id,
            ebp_name: ebp.into(),
        };
        ScenarioMap {
            vfs_base: "soak-test".into(),
            info: ScenarioInfo {
                scenario_name: "soak-test".into(),
                max_players: 2,
                playable_width: 256.0,
                playable_height: 256.0,
                points: vec![
                    pt(-80.0, 0.0, 0, "starting_position"),
                    pt(80.0, 0.0, 1, "starting_position"),
                    pt(0.0, 20.0, -1, "victory_point"),
                ],
            },
            heightfield: Heightfield {
                width: 2,
                height: 2,
                cell_size: 256.0,
                heights: vec![0.0; 4],
                min_height: 0.0,
                max_height: 0.0,
            },
            impass: None,
            territory: None,
            cover: CoverGrid {
                width: 32,
                height: 32,
                cells: vec![0; 32 * 32],
                objects: Vec::new(),
            },
            placed_entities: Vec::new(),
            terrain_layers: Vec::new(),
            terrain_decals: Vec::new(),
            terrain_splines: Vec::new(),
        }
    }

    fn world() -> SimWorld {
        let setup = MatchSetup {
            seed: 7,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        };
        SimWorld::from_map_with_setup(tiny_map(), ArmyStatsDb::defaults(), &setup)
    }

    #[test]
    fn clean_world_has_no_violations() {
        let w = world();
        let mut c = SoakChecker::new(&w);
        c.on_tick(&w);
        c.checkpoint(&w);
        assert!(c.violations.is_empty(), "{:?}", c.violations);
    }

    #[test]
    fn popcap_leak_is_caught() {
        let mut w = world();
        w.players[0].popcap_used += 3;
        let mut c = SoakChecker::new(&w);
        c.checkpoint(&w);
        assert_eq!(c.popcap_delta, 3);
        assert!(c.violations.iter().any(|v| v.kind == "popcap"));
    }

    #[test]
    fn nan_and_out_of_bounds_squads_are_caught() {
        let mut w = world();
        let ids: Vec<u32> = w.squads.keys().copied().collect();
        w.squads.get_mut(&ids[0]).unwrap().turret_yaw = f32::NAN;
        w.squads.get_mut(&ids[1]).unwrap().x = 500.0;
        let mut c = SoakChecker::new(&w);
        c.checkpoint(&w);
        assert!(c.violations.iter().any(|v| v.kind == "nan"));
        assert!(c.violations.iter().any(|v| v.kind == "out_of_bounds"));
    }

    #[test]
    fn the_report_counts_mines_begun_and_finished() {
        let c = SoakChecker {
            mines: BTreeMap::from([(1, (0, true)), (2, (0, false)), (3, (1, true))]),
            ..Default::default()
        };
        assert_eq!(c.mine_counts(), [(2, 1), (1, 1)]);
    }

    #[test]
    fn a_squad_running_in_place_for_six_seconds_is_stuck() {
        let mut w = world();
        let id = *w.squads.keys().next().unwrap();
        let mut c = SoakChecker::new(&w);
        for t in 0..=STUCK_WINDOW_TICKS as u64 {
            w.tick = t;
            let sq = w.squads.get_mut(&id).unwrap();
            sq.cur_speed = 3.0;
            // Dancing: back and forth around one spot.
            sq.x = -60.0 + if t % 2 == 0 { 0.3 } else { -0.3 };
            c.on_tick(&w);
        }
        assert_eq!(c.stuck, 1);
        // Real progress is never flagged.
        let mut c = SoakChecker::new(&w);
        for t in 0..=STUCK_WINDOW_TICKS as u64 * 2 {
            w.tick = t;
            let sq = w.squads.get_mut(&id).unwrap();
            sq.x = -60.0 + t as f32 * 0.4;
            c.on_tick(&w);
        }
        assert_eq!(c.stuck, 0);
        // Out 10 m and back within the window (an order, then a retreat) is not stuck.
        let mut c = SoakChecker::new(&w);
        for t in 0..=STUCK_WINDOW_TICKS as u64 {
            w.tick = t;
            let sq = w.squads.get_mut(&id).unwrap();
            let half = STUCK_WINDOW_TICKS as f32 / 2.0;
            sq.x = -60.0 + (half - (t as f32 - half).abs()) * 0.4;
            c.on_tick(&w);
        }
        assert_eq!(c.stuck, 0);
    }

    #[test]
    fn a_three_point_turn_is_not_stuck_but_a_hull_shuttling_or_circling_is() {
        let mut w = world();
        let id = *w.squads.keys().next().unwrap();
        // 1.8 m forward, 1.8 m back, both three seconds long, at the place it came from: `turn`
        // is how far the hull comes round meanwhile.
        let mut drive = |role: SquadRole, turn: f32| {
            let mut c = SoakChecker::new(&w);
            for t in 0..=STUCK_WINDOW_TICKS as u64 {
                w.tick = t;
                let sq = w.squads.get_mut(&id).unwrap();
                let half = STUCK_WINDOW_TICKS as f32 / 2.0;
                sq.role = role;
                sq.cur_speed = 1.2;
                sq.facing_yaw = 2.0 + turn * t as f32 / STUCK_WINDOW_TICKS as f32;
                sq.x = -60.0 + (half - (t as f32 - half).abs()) * 0.075;
                c.on_tick(&w);
            }
            c.stuck
        };
        assert_eq!(drive(SquadRole::ScoutVehicle, 0.0), 1, "to and fro");
        assert_eq!(
            drive(SquadRole::ScoutVehicle, std::f32::consts::PI),
            0,
            "a turn"
        );
        assert_eq!(
            drive(SquadRole::ScoutVehicle, -2.0),
            0,
            "a turn to the left"
        );
        let round = std::f32::consts::TAU;
        assert_eq!(
            drive(SquadRole::ScoutVehicle, round),
            1,
            "once round a waypoint"
        );
        // Men turn on the spot: they have no such excuse.
        assert_eq!(drive(SquadRole::LineInfantry, std::f32::consts::PI), 1);
    }

    #[test]
    fn one_about_turn_is_two_walks_but_a_squad_sent_to_and_fro_is_dancing() {
        let mut w = world();
        let id = *w.squads.keys().next().unwrap();
        // A crawl at 1.2 m/s between two places, turned round every `every` ticks: far enough
        // from any place it set out from only when that happens once.
        let mut crawl = |every: u64, ticks: u64| {
            let mut c = SoakChecker::new(&w);
            let mut x = -60.0f32;
            for t in 0..=ticks {
                w.tick = t;
                let sq = w.squads.get_mut(&id).unwrap();
                let out = (t / every).is_multiple_of(2);
                sq.cur_speed = 1.2;
                sq.target_pos = Some((if out { -40.0 } else { -80.0 }, sq.z));
                sq.waypoints.clear();
                x += if out { 0.05 } else { -0.05 };
                sq.x = x;
                c.on_tick(&w);
            }
            c.stuck
        };
        let window = STUCK_WINDOW_TICKS as u64;
        assert_eq!(crawl(window / 2, window), 0, "once out, once back");
        assert_eq!(
            crawl(window / 2, 4 * window),
            1,
            "out and back, out and back"
        );
        assert_eq!(crawl(8, 2 * window), 1, "a step this way, a step that way");
    }

    #[test]
    fn a_slow_walk_out_and_a_retreat_back_is_not_stuck_but_a_frozen_retreat_is() {
        let mut w = world();
        let id = *w.squads.keys().next().unwrap();
        // Wire-slowed: 0.6 m/s out for 3 s, then a retreat at 1 m/s straight back.
        let mut c = SoakChecker::new(&w);
        let mut x = -60.0f32;
        for t in 0..=STUCK_WINDOW_TICKS as u64 + 8 {
            w.tick = t;
            let sq = w.squads.get_mut(&id).unwrap();
            let back = t >= 24;
            sq.retreating = back;
            sq.cur_speed = if back { 1.0 } else { 0.6 };
            x += if back { -0.125 } else { 0.075 };
            sq.x = x;
            c.on_tick(&w);
        }
        assert_eq!(c.stuck, 0, "{:?}", c.violations);
        // A retreat that then runs in place for six seconds is still caught.
        let mut c = SoakChecker::new(&w);
        for t in 0..=STUCK_WINDOW_TICKS as u64 + 30 {
            w.tick = t;
            let sq = w.squads.get_mut(&id).unwrap();
            sq.retreating = t >= 20;
            sq.cur_speed = 5.0;
            sq.x = if t < 20 {
                -60.0 + t as f32 * 0.4
            } else {
                -52.0
            };
            c.on_tick(&w);
        }
        assert_eq!(c.stuck, 1);
    }

    #[test]
    fn a_crawl_gets_a_window_long_enough_to_cover_six_metres() {
        let steady = |v: f32| stuck_window_ticks(std::iter::repeat_n(v, 200));
        assert_eq!(steady(3.0), Some(STUCK_WINDOW_TICKS));
        assert_eq!(steady(1.0), Some(STUCK_WINDOW_TICKS));
        assert_eq!(steady(0.6), Some(80));
        assert_eq!(steady(0.36), Some(134));
        // Milestone 71: the pace is the one it made, not the one it makes now. Three seconds
        // at 1 m/s after a crawl at 0.4 m/s are 3 m, and the crawl counts for the rest.
        let mixed = (0..200).map(|i| if i < 24 { 1.0 } else { 0.4 });
        assert_eq!(stuck_window_ticks(mixed), Some(84));
        assert_eq!(stuck_window_ticks(std::iter::repeat_n(5.0, 47)), None);
        let mut w = world();
        let id = *w.squads.keys().next().unwrap();
        // Wire-slowed at 0.6 m/s: 1.9 m up to a sandbag row, 1.2 m back, then away round it.
        let mut c = SoakChecker::new(&w);
        let mut x = -60.0f32;
        for t in 0..=120u64 {
            w.tick = t;
            let sq = w.squads.get_mut(&id).unwrap();
            sq.cur_speed = 0.6;
            x += if t < 26 {
                0.075
            } else if t < 42 {
                -0.075
            } else {
                0.075
            };
            sq.x = x;
            c.on_tick(&w);
        }
        assert_eq!(c.stuck, 0, "{:?}", c.violations);
        // The same crawl going nowhere for 10 s is stuck.
        let mut c = SoakChecker::new(&w);
        for t in 0..=80u64 {
            w.tick = t;
            let sq = w.squads.get_mut(&id).unwrap();
            sq.cur_speed = 0.6;
            sq.x = -60.0 + if t % 2 == 0 { 0.05 } else { -0.05 };
            c.on_tick(&w);
            assert_eq!(c.stuck, u32::from(t == 80), "tick {t}");
        }
    }

    #[test]
    fn idle_manpower_float_is_an_economy_stall() {
        let mut w = world();
        w.players[0].resources.manpower = 1500.0;
        let mut c = SoakChecker::new(&w);
        c.checkpoint(&w);
        assert!(c.violations.iter().any(|v| v.kind == "float"));
    }

    #[test]
    fn every_army_appears_in_the_soak_scenarios() {
        let all: BTreeSet<String> = scenarios()
            .iter()
            .flat_map(|s| {
                s.team0
                    .iter()
                    .chain(s.team1.iter())
                    .map(|f| format!("{f:?}"))
            })
            .collect();
        assert_eq!(all.len(), 5);
        assert_eq!(scenarios().len(), 5);
    }
}
