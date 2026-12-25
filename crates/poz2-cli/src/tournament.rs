//! Milestone 74 lane A: a headless 5×5 faction tournament, determinism, `.oc2rec`
//! replay round-trips, and mid-match save/load.
//!
//! `crates/poz2-sim/tests/m74_tournament.rs` includes this file so
//! `cargo test -p poz2-sim --test m74_tournament` and `poz2 tournament` run one
//! implementation. Maps and stats are read from the installed game at runtime.
//!
//! The 25-matchup matrix is every faction against every faction, including mirrors.
//! Pairings 1–9 are 1v1 on Langreskaya, 10–17 are 2v2 on Minsk Pocket (the faction
//! twice on each team), and 18–25 are 4v4 on Red Ball Express. Every seat is the same
//! AI level. No level changes resources, income, popcap, stats, or fog of war.
//!
//! `--torture` (Milestone 85) plays the stress line-up over the full twenty minutes at several
//! seeds and AI levels, and holds every field of the world to the first run at twenty-four
//! marks: when the AIs play it again, when the `.oc2rec` file is played back, and when a
//! save from early, half-way and late in the match is loaded and played on.
//!
//! Matches play the full tick count after a victory-point win (`continue_after_victory`)
//! so tech can keep going. The winner is whoever first reached 0 VP; the VP in the
//! table is the score at that moment.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Instant;

use poz2_map::ScenarioMap;
use poz2_sim::match_play::match_metrics::{
    ai_with_terrain, came_round, AboutTurn, BattleCounts, BattleProbe, FlowCounts, FlowProbe,
};
use poz2_sim::{
    ArmyStatsDb, BuildingKind, Faction, MatchSetup, PlayerController, PlayerId, SIM_TICK_HZ,
    SimCommand, SimWorld, TacticalAiController, TeamId,
};
use poz2_vfs::Vfs;
use serde::{Deserialize, Serialize};

const FACTIONS: [Faction; 5] = [
    Faction::Soviet,
    Faction::Wehrmacht,
    Faction::UsForces,
    Faction::Okw,
    Faction::British,
];

const REPLAY_FORMAT_VERSION: u32 = 1;
const FULL_MATRIX_TICKS: u64 = 9_600;
const STRESS_TICKS: u64 = 1_600;
const SMOKE_TICKS: u64 = 200;
const SAVE_MARKS: [u64; 2] = [2_400, 4_800];
const SAVE_END: u64 = 7_200;
/// Milestone 85, `--torture`: every field of the world is written down this many times a match.
const TORTURE_MARKS: u64 = 24;
/// The marks at which the match is saved, to be loaded and played on.
const TORTURE_SAVES: [u64; 3] = [3, 10, 19];
/// The AI level of each seed in turn.
const TORTURE_LEVELS: [u8; 4] = [10, 20, 15, 5];

const BOUNDS_TOLERANCE_M: f32 = 4.0;
const WALK_ON_OUTSIDE_M: f32 = 16.0;
const FLOAT_MP: f32 = 1_200.0;
const FLOAT_MIN_SQUADS: usize = 3;
const STUCK_SPEED_MPS: f32 = 0.35;
const STUCK_WINDOW_TICKS: usize = 48;
const STUCK_NET_M: f32 = 1.0;
const STUCK_EXCURSION_M: f32 = 2.5;
const STUCK_PACE_M: f32 = 6.0;
const STUCK_MAX_WINDOW_TICKS: usize = 160;
const DETAIL_CAP: usize = 8;

/// What `poz2 tournament` was asked to run.
#[derive(Debug, Clone)]
pub struct TournamentOpts {
    pub ticks: u64,
    pub full: bool,
    pub matrix: bool,
    pub stress: bool,
    pub save_load: bool,
    /// Twenty-minute matches at several seeds and levels, field by field.
    pub torture: bool,
    /// Seeds of the torture set.
    pub seeds: u64,
    pub seed: u64,
    pub level: u8,
    pub jobs: usize,
    pub only: Option<String>,
}

impl Default for TournamentOpts {
    fn default() -> Self {
        Self {
            ticks: 0,
            full: false,
            matrix: false,
            stress: false,
            save_load: false,
            torture: false,
            seeds: 4,
            seed: 42,
            level: 10,
            jobs: 0,
            only: None,
        }
    }
}

impl TournamentOpts {
    #[cfg(test)]
    fn smoke_opts() -> Self {
        Self {
            ticks: SMOKE_TICKS,
            ..Self::default()
        }
    }

    fn is_smoke(&self) -> bool {
        !self.full && !self.matrix && !self.stress && !self.save_load && !self.torture
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Venue {
    Langres,
    Minsk,
    RedBall,
}

impl Venue {
    fn query(self) -> &'static str {
        match self {
            Self::Langres => "(2-4)_langres/langres",
            Self::Minsk => "4p_minsk_pocket_frontline",
            Self::RedBall => "8p_redball_express",
        }
    }

    fn tag(self) -> &'static str {
        match self {
            Self::Langres => "langres",
            Self::Minsk => "minsk",
            Self::RedBall => "redball",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Langres => "Langreskaya",
            Self::Minsk => "Minsk Pocket",
            Self::RedBall => "Red Ball Express",
        }
    }
}

struct Spec {
    name: String,
    venue: Venue,
    team0: Vec<Faction>,
    team1: Vec<Faction>,
    seed: u64,
    ticks: u64,
}

struct Flags {
    determinism: bool,
    replay: bool,
    /// [`torture_one`] instead of the two checks above.
    torture: bool,
    level: u8,
}

struct Arena<'a> {
    vfs: &'a Vfs,
    stats: ArmyStatsDb,
    langres: Option<ScenarioMap>,
    minsk: Option<ScenarioMap>,
    redball: Option<ScenarioMap>,
}

impl<'a> Arena<'a> {
    fn new(vfs: &'a Vfs) -> Self {
        Self {
            vfs,
            stats: ArmyStatsDb::load_from_vfs(vfs),
            langres: None,
            minsk: None,
            redball: None,
        }
    }

    fn ensure(&mut self, venue: Venue) -> Result<(), String> {
        if self.slot(venue).is_some() {
            return Ok(());
        }
        let map = ScenarioMap::load_from_vfs(self.vfs, venue.query()).map_err(|e| e.to_string())?;
        match venue {
            Venue::Langres => self.langres = Some(map),
            Venue::Minsk => self.minsk = Some(map),
            Venue::RedBall => self.redball = Some(map),
        }
        Ok(())
    }

    fn ensure_all(&mut self, specs: &[Spec]) -> Result<(), String> {
        for spec in specs {
            self.ensure(spec.venue)?;
        }
        Ok(())
    }

    fn slot(&self, venue: Venue) -> &Option<ScenarioMap> {
        match venue {
            Venue::Langres => &self.langres,
            Venue::Minsk => &self.minsk,
            Venue::RedBall => &self.redball,
        }
    }

    fn map(&self, venue: Venue) -> Result<ScenarioMap, String> {
        self.slot(venue)
            .clone()
            .ok_or_else(|| format!("{} was not loaded", venue.tag()))
    }
}

fn short(faction: Faction) -> &'static str {
    match faction {
        Faction::Soviet => "SOV",
        Faction::Wehrmacht => "OST",
        Faction::UsForces => "USF",
        Faction::Okw => "OKW",
        Faction::British => "UKF",
    }
}

fn faction_index(faction: Faction) -> usize {
    FACTIONS.iter().position(|&f| f == faction).unwrap_or(0)
}

fn shape_label(per_team: usize) -> &'static str {
    match per_team {
        1 => "1v1",
        2 => "2v2",
        4 => "4v4",
        _ => "NvN",
    }
}

fn building_tier(kind: BuildingKind) -> u8 {
    match kind {
        BuildingKind::Hq | BuildingKind::BaseBunker => 0,
        BuildingKind::Barracks => 1,
        BuildingKind::SupportDepot => 2,
        BuildingKind::MotorPool => 3,
        BuildingKind::TankDepot => 4,
    }
}

/// Highest tier building this army can place. US Forces, OKW and the British have no
/// separate T4 structure (their top post is the T3 building).
fn tier_goal(faction: Faction) -> u8 {
    match faction {
        Faction::Soviet | Faction::Wehrmacht => 4,
        Faction::UsForces | Faction::Okw | Faction::British => 3,
    }
}

fn matrix_shape(index: usize) -> (Venue, usize) {
    if index < 9 {
        (Venue::Langres, 1)
    } else if index < 17 {
        (Venue::Minsk, 2)
    } else {
        (Venue::RedBall, 4)
    }
}

fn spec(
    name: &str,
    venue: Venue,
    team0: &[Faction],
    team1: &[Faction],
    seed: u64,
    ticks: u64,
) -> Spec {
    Spec {
        name: format!("{name} {}", venue.tag()),
        venue,
        team0: team0.to_vec(),
        team1: team1.to_vec(),
        seed,
        ticks,
    }
}

fn matrix_specs(seed: u64, ticks: u64) -> Vec<Spec> {
    let mut out = Vec::with_capacity(25);
    let mut index = 0usize;
    for &a in &FACTIONS {
        for &b in &FACTIONS {
            let (venue, n) = matrix_shape(index);
            out.push(Spec {
                name: format!(
                    "{:02} {} vs {} {}",
                    index + 1,
                    short(a),
                    short(b),
                    venue.tag()
                ),
                venue,
                team0: vec![a; n],
                team1: vec![b; n],
                seed: seed.wrapping_add(index as u64),
                ticks,
            });
            index += 1;
        }
    }
    out
}

fn stress_specs(seed: u64, ticks: u64) -> Vec<Spec> {
    let sov = Faction::Soviet;
    let ost = Faction::Wehrmacht;
    let usf = Faction::UsForces;
    let okw = Faction::Okw;
    let ukf = Faction::British;
    vec![
        spec(
            "stress SOV vs OST",
            Venue::Langres,
            &[sov],
            &[ost],
            seed,
            ticks,
        ),
        spec(
            "stress USF vs OKW",
            Venue::Langres,
            &[usf],
            &[okw],
            seed.wrapping_add(1),
            ticks,
        ),
        spec(
            "stress UKF vs OST",
            Venue::Langres,
            &[ukf],
            &[ost],
            seed.wrapping_add(2),
            ticks,
        ),
        spec(
            "stress SOV vs SOV",
            Venue::Langres,
            &[sov],
            &[sov],
            seed.wrapping_add(3),
            ticks,
        ),
        spec(
            "stress UKF vs USF",
            Venue::Langres,
            &[ukf],
            &[usf],
            seed.wrapping_add(4),
            ticks,
        ),
        spec(
            "stress OST vs OKW",
            Venue::Langres,
            &[ost],
            &[okw],
            seed.wrapping_add(5),
            ticks,
        ),
        spec(
            "stress minsk SOV mirror",
            Venue::Minsk,
            &[sov, sov],
            &[sov, sov],
            seed.wrapping_add(6),
            ticks,
        ),
        spec(
            "stress minsk UKF+USF",
            Venue::Minsk,
            &[ukf, usf],
            &[ukf, usf],
            seed.wrapping_add(7),
            ticks,
        ),
        spec(
            "stress minsk OST+OKW",
            Venue::Minsk,
            &[ost, okw],
            &[ost, okw],
            seed.wrapping_add(8),
            ticks,
        ),
        spec(
            "stress redball 4v4",
            Venue::RedBall,
            &[sov, usf, ukf, sov],
            &[ost, okw, ost, okw],
            seed.wrapping_add(9),
            ticks,
        ),
    ]
}

/// The seeds of the torture set, each with its AI level.
fn torture_seeds(opts: &TournamentOpts) -> Vec<(u64, u8)> {
    let levels = TORTURE_LEVELS.iter().cycle();
    (0..opts.seeds.max(1))
        .map(|n| opts.seed.wrapping_add(100 * n))
        .zip(levels.copied())
        .collect()
}

/// The stress line-up, the longest match first.
fn torture_specs(seed: u64, ticks: u64) -> Vec<Spec> {
    let mut specs = stress_specs(seed, ticks);
    specs.reverse();
    for spec in &mut specs {
        spec.name = spec.name.replace("stress", "torture");
    }
    specs
}

fn save_specs(seed: u64) -> Vec<Spec> {
    vec![
        spec(
            "save SOV vs OST",
            Venue::Langres,
            &[Faction::Soviet],
            &[Faction::Wehrmacht],
            seed,
            SAVE_END,
        ),
        spec(
            "save SOV vs SOV",
            Venue::Langres,
            &[Faction::Soviet],
            &[Faction::Soviet],
            seed.wrapping_add(1),
            SAVE_END,
        ),
        spec(
            "save UKF vs USF",
            Venue::Langres,
            &[Faction::British],
            &[Faction::UsForces],
            seed.wrapping_add(2),
            SAVE_END,
        ),
    ]
}

fn keep(specs: Vec<Spec>, only: Option<&str>) -> Vec<Spec> {
    let Some(query) = only
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| !s.is_empty())
    else {
        return specs;
    };
    specs
        .into_iter()
        .filter(|spec| spec.name.to_ascii_lowercase().contains(&query))
        .collect()
}

fn stuck_window_ticks(speeds: impl Iterator<Item = f32>) -> Option<usize> {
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

struct Track {
    /// Position, speed and heading.
    samples: VecDeque<(f32, f32, f32, f32)>,
    flagged: bool,
    retreating: bool,
    turn: AboutTurn,
}

struct SeatTrack {
    faction: Faction,
    team: TeamId,
    max_tier: u8,
    tiers: [bool; 5],
    mg: u32,
    at: u32,
    vehicles: u32,
    armor: u32,
    commander: u32,
    seen: BTreeSet<u32>,
    max_mp: f32,
    max_fuel: f32,
    stuck: u32,
    float_noted: bool,
}

struct Checker {
    players: Vec<SeatTrack>,
    tracks: BTreeMap<u32, Track>,
    cooldowns: Vec<BTreeMap<String, f32>>,
    unlocks: Vec<usize>,
    nans: u32,
    bounds: u32,
    popcap_delta: u32,
    stuck: u32,
    details: Vec<String>,
    soft: Vec<String>,
}

impl Checker {
    fn new(world: &SimWorld) -> Self {
        let n = world.players.len();
        let mut players = Vec::with_capacity(n);
        for p in &world.players {
            players.push(SeatTrack {
                faction: p.faction,
                team: p.team,
                max_tier: 0,
                tiers: [false; 5],
                mg: 0,
                at: 0,
                vehicles: 0,
                armor: 0,
                commander: 0,
                seen: BTreeSet::new(),
                max_mp: p.resources.manpower,
                max_fuel: p.resources.fuel,
                stuck: 0,
                float_noted: false,
            });
        }
        let mut checker = Self {
            players,
            tracks: BTreeMap::new(),
            cooldowns: vec![BTreeMap::new(); n],
            unlocks: vec![0; n],
            nans: 0,
            bounds: 0,
            popcap_delta: 0,
            stuck: 0,
            details: Vec::new(),
            soft: Vec::new(),
        };
        for sq in world.squads.values() {
            if let Some(seat) = checker.players.get_mut(sq.owner as usize) {
                seat.seen.insert(sq.id);
            }
        }
        checker
    }

    fn detail(&mut self, line: String) {
        if self.details.len() < DETAIL_CAP {
            self.details.push(line);
        }
    }

    fn on_tick(&mut self, world: &SimWorld) {
        self.note_stuck(world);
        self.note_new_squads(world);
        self.note_commander(world);
        self.note_structures(world);
        self.note_invariants(world);
    }

    fn note_stuck(&mut self, world: &SimWorld) {
        let mut alive = BTreeSet::new();
        for sq in world.squads.values() {
            alive.insert(sq.id);
            let track = self.tracks.entry(sq.id).or_insert_with(|| Track {
                samples: VecDeque::new(),
                flagged: false,
                retreating: sq.retreating,
                turn: AboutTurn::default(),
            });
            let turned = track
                .turn
                .begins_anew(sq, world.tick, STUCK_WINDOW_TICKS as u64);
            let parked = sq.models == 0
                || sq.garrisoned_in.is_some()
                || sq.boarded_in.is_some()
                || sq.dodge_timer_secs > 0.0;
            if parked || sq.cur_speed <= STUCK_SPEED_MPS {
                track.samples.clear();
                track.flagged = false;
                continue;
            }
            if track.retreating != sq.retreating || turned {
                track.retreating = sq.retreating;
                track.samples.clear();
                track.flagged = false;
            }
            track
                .samples
                .push_back((sq.x, sq.z, sq.cur_speed, sq.facing_yaw));
            if track.samples.len() > STUCK_MAX_WINDOW_TICKS + 1 {
                track.samples.pop_front();
            }
            let window = stuck_window_ticks(track.samples.iter().rev().map(|p| p.2))
                .filter(|w| track.samples.len() > *w);
            if let Some(window) = window.filter(|_| !track.flagged) {
                let from = track.samples.len() - 1 - window;
                let (x0, z0, _, yaw0) = track.samples[from];
                let net = ((sq.x - x0).powi(2) + (sq.z - z0).powi(2)).sqrt();
                let roam = track
                    .samples
                    .iter()
                    .skip(from)
                    .map(|&(x, z, _, _)| (x - x0).powi(2) + (z - z0).powi(2))
                    .fold(0.0f32, f32::max)
                    .sqrt();
                if net < STUCK_NET_M
                    && roam < STUCK_EXCURSION_M
                    && !came_round(sq.role, yaw0, sq.facing_yaw)
                {
                    track.flagged = true;
                    self.stuck += 1;
                    if let Some(seat) = self.players.get_mut(sq.owner as usize) {
                        seat.stuck += 1;
                    }
                    self.detail(format!(
                        "stuck squad {} '{}' ({:?}, P{}) at ({:.1}, {:.1}) moved {net:.2} m in {:.0} s to tick {}, order {:?}",
                        sq.id,
                        sq.display_name,
                        sq.role,
                        sq.owner,
                        sq.x,
                        sq.z,
                        window as f32 / SIM_TICK_HZ as f32,
                        world.tick,
                        sq.order
                    ));
                }
            }
        }
        self.tracks.retain(|id, _| alive.contains(id));
    }

    fn note_new_squads(&mut self, world: &SimWorld) {
        for sq in world.squads.values() {
            let Some(seat) = self.players.get_mut(sq.owner as usize) else {
                continue;
            };
            if !seat.seen.insert(sq.id) {
                continue;
            }
            if sq.role == poz2_sim::SquadRole::MachineGun {
                seat.mg += 1;
            }
            if sq.role == poz2_sim::SquadRole::AtGun {
                seat.at += 1;
            }
            if sq.role.is_vehicle() {
                seat.vehicles += 1;
            }
            if sq.role.is_heavy_armor() {
                seat.armor += 1;
            }
        }
    }

    fn note_commander(&mut self, world: &SimWorld) {
        for (i, p) in world.players.iter().enumerate() {
            let mut now = BTreeMap::new();
            for (kind, left) in &p.ability_cooldowns {
                now.insert(format!("{kind:?}"), *left);
            }
            for (path, left) in &p.doctrine_cooldowns {
                now.insert(path.clone(), *left);
            }
            let prev = &self.cooldowns[i];
            let fired = now
                .iter()
                .filter(|(k, v)| **v > prev.get(*k).copied().unwrap_or(0.0) + 0.5)
                .count() as u32;
            let bought = p.doctrine_unlocks.len().saturating_sub(self.unlocks[i]) as u32;
            self.players[i].commander += fired + bought;
            self.cooldowns[i] = now;
            self.unlocks[i] = p.doctrine_unlocks.len();
        }
    }

    fn note_structures(&mut self, world: &SimWorld) {
        for b in &world.buildings {
            if !b.is_complete() {
                continue;
            }
            let Some(seat) = self.players.get_mut(b.owner as usize) else {
                continue;
            };
            let tier = building_tier(b.kind);
            if (tier as usize) < seat.tiers.len() {
                seat.tiers[tier as usize] = true;
            }
            seat.max_tier = seat.max_tier.max(tier);
        }
    }

    fn note_invariants(&mut self, world: &SimWorld) {
        let hw = world.playable_width * 0.5 + BOUNDS_TOLERANCE_M;
        let hh = world.playable_height * 0.5 + BOUNDS_TOLERANCE_M;
        for sq in world.squads.values() {
            if sq.models == 0 {
                continue;
            }
            let fields = [
                ("x", sq.x),
                ("z", sq.z),
                ("hp", sq.current_model_hp),
                ("facing", sq.facing_yaw),
                ("turret", sq.turret_yaw),
                ("speed", sq.cur_speed),
            ];
            if let Some((name, value)) = fields.iter().find(|(_, v)| !v.is_finite()) {
                self.nans += 1;
                self.detail(format!(
                    "non-finite {name} on squad {} '{}' P{} ({value})",
                    sq.id, sq.display_name, sq.owner
                ));
                continue;
            }
            if sq.model_hps.iter().any(|hp| !hp.is_finite()) {
                self.nans += 1;
                self.detail(format!(
                    "non-finite model hp on squad {} '{}'",
                    sq.id, sq.display_name
                ));
            }
            let extra = if world.squad_walking_on(sq.id) {
                WALK_ON_OUTSIDE_M
            } else {
                0.0
            };
            if sq.x.abs() > hw + extra || sq.z.abs() > hh + extra {
                self.bounds += 1;
                self.detail(format!(
                    "out of bounds squad {} '{}' at ({:.1}, {:.1})",
                    sq.id, sq.display_name, sq.x, sq.z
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
            let live = world
                .squads
                .values()
                .filter(|s| s.owner == p.id && s.models > 0)
                .count();
            let float_line = self.players.get_mut(p.id as usize).and_then(|seat| {
                seat.max_mp = seat.max_mp.max(p.resources.manpower);
                seat.max_fuel = seat.max_fuel.max(p.resources.fuel);
                if world.tick >= 2_400
                    && p.resources.manpower > FLOAT_MP
                    && live < FLOAT_MIN_SQUADS
                    && !seat.float_noted
                {
                    seat.float_noted = true;
                    Some(format!(
                        "P{} {:?} floats {:.0} MP with only {live} squads at tick {}",
                        p.id, p.faction, p.resources.manpower, world.tick
                    ))
                } else {
                    None
                }
            });
            if delta != 0 {
                self.popcap_delta = self.popcap_delta.max(delta);
                self.detail(format!(
                    "P{} {:?} popcap_used {} != live {} (queued {queued})",
                    p.id, p.faction, p.popcap_used, expected
                ));
            }
            if let Some(line) = float_line {
                self.soft.push(line);
            }
        }
    }
}

struct SeatReport {
    faction: Faction,
    team: TeamId,
    tier: u8,
    tiers: [bool; 5],
    mg: u32,
    at: u32,
    vehicles: u32,
    armor: u32,
    commander: u32,
    max_mp: f32,
    max_fuel: f32,
    end_mp: f32,
    end_fuel: f32,
    stuck: u32,
    produced: u32,
    live: usize,
}

struct MatchReport {
    name: String,
    venue: String,
    shape: String,
    ticks: u64,
    hash: u64,
    score_vp: [i32; 2],
    winner: Option<TeamId>,
    won_at: Option<u64>,
    seats: Vec<SeatReport>,
    stuck: u32,
    nans: u32,
    bounds: u32,
    popcap_delta: u32,
    hash_check: Option<u64>,
    replay_ok: Option<bool>,
    notes: Vec<String>,
    details: Vec<String>,
    soft: Vec<String>,
    battle: Vec<(Faction, BattleCounts)>,
    flow: FlowCounts,
    secs: f64,
}

impl MatchReport {
    fn hard_ok(&self) -> bool {
        self.stuck == 0
            && self.nans == 0
            && self.bounds == 0
            && self.popcap_delta == 0
            && self.hash_check.is_none_or(|h| h == self.hash)
            && self.replay_ok.unwrap_or(true)
    }

    fn result_label(&self) -> String {
        let Some(winner) = self.winner else {
            return "draw".to_string();
        };
        let mut kind = None;
        for seat in self.seats.iter().filter(|s| s.team == winner) {
            match kind {
                None => kind = Some(seat.faction),
                Some(faction) if faction != seat.faction => return format!("T{winner}"),
                _ => {}
            }
        }
        kind.map(short).unwrap_or("?").to_string()
    }

    fn team_tier(&self, team: TeamId) -> u8 {
        self.seats
            .iter()
            .filter(|s| s.team == team)
            .map(|s| s.tier)
            .max()
            .unwrap_or(0)
    }

    fn line(&self) -> String {
        let det = match self.hash_check {
            Some(h) if h == self.hash => "det PASS",
            Some(_) => "det FAIL",
            None => "det off",
        };
        let replay = match self.replay_ok {
            Some(true) => "replay PASS",
            Some(false) => "replay FAIL",
            None => "replay off",
        };
        format!(
            "{:<28} {:<8} {:<4} {:<6} {:>11} T{}/T{} stuck {:<3} pop {:<3} nan {:<3} bounds {:<3} {det:<8} {replay:<11} {:#018x} {:<8} {:>6.1}s",
            self.name,
            self.venue,
            self.shape,
            self.result_label(),
            format!("{}/{}", self.score_vp[0], self.score_vp[1]),
            self.team_tier(0),
            self.team_tier(1),
            self.stuck,
            self.popcap_delta,
            self.nans,
            self.bounds,
            self.hash,
            self.won_at
                .map(|t| format!("won@{t}"))
                .unwrap_or_else(|| "open".to_string()),
            self.secs
        )
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct SetupRecord {
    seed: u64,
    players: Vec<(TeamId, Faction)>,
}

impl SetupRecord {
    fn from_spec(spec: &Spec) -> Self {
        let mut players = Vec::new();
        for &faction in &spec.team0 {
            players.push((0, faction));
        }
        for &faction in &spec.team1 {
            players.push((1, faction));
        }
        Self {
            seed: spec.seed,
            players,
        }
    }

    fn to_setup(&self) -> MatchSetup {
        MatchSetup {
            seed: self.seed,
            players: self.players.clone(),
        }
    }
}

type PlayerLoadout = (PlayerId, [Option<u32>; 3], [Option<u32>; 3]);

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct RecordedReplay {
    version: u32,
    name: String,
    is_autosave: bool,
    timestamp_unix: u64,
    map_path: String,
    map_name: String,
    setup: SetupRecord,
    local_player_id: PlayerId,
    total_ticks: u64,
    commands: Vec<(u64, PlayerId, SimCommand)>,
    #[serde(default)]
    player_loadouts: Vec<PlayerLoadout>,
}

impl RecordedReplay {
    fn to_bytes(&self) -> Result<Vec<u8>, String> {
        serde_json::to_vec_pretty(self).map_err(|e| e.to_string())
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let replay: Self = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if replay.version > REPLAY_FORMAT_VERSION {
            return Err(format!(
                "replay format {} is newer than {REPLAY_FORMAT_VERSION}",
                replay.version
            ));
        }
        Ok(replay)
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Outcome {
    tick: u64,
    hash: u64,
    vp: [i32; 2],
    winner: Option<TeamId>,
    squads: Vec<usize>,
    models: Vec<u32>,
}

impl Outcome {
    fn of(world: &SimWorld) -> Self {
        let n = world.players.len();
        let mut squads = vec![0usize; n];
        let mut models = vec![0u32; n];
        for sq in world.squads.values() {
            let i = usize::from(sq.owner);
            if i < n {
                squads[i] += 1;
                models[i] += sq.models;
            }
        }
        Self {
            tick: world.tick,
            hash: world.state_hash(),
            vp: world.team_vp,
            winner: world.winner_team,
            squads,
            models,
        }
    }
}

struct Session {
    world: SimWorld,
    ais: Vec<TacticalAiController>,
    checker: Checker,
    /// Milestone 85: how well each seat is fought, and how smoothly its men walk.
    battle: BattleProbe,
    flow: FlowProbe,
    decided: Option<(u64, TeamId)>,
    score_vp: [i32; 2],
}

impl Session {
    fn open(arena: &Arena<'_>, spec: &Spec, level: u8) -> Result<Self, String> {
        let map = arena.map(spec.venue)?;
        let setup = SetupRecord::from_spec(spec).to_setup();
        let mut world = SimWorld::from_map_with_setup(map, arena.stats.clone(), &setup);
        world.enrich_world_buildings_from_vfs(arena.vfs);
        world.bake_house_nav();
        world.continue_after_victory = true;
        let ais = world
            .players
            .iter()
            .map(|p| {
                // BUG-482: the game gives every AI the map's cover; so does the harness.
                ai_with_terrain(TacticalAiController::new_with_level(p.id, level), &world)
            })
            .collect();
        let checker = Checker::new(&world);
        let battle = BattleProbe::new(&world);
        let score_vp = world.team_vp;
        let mut session = Self {
            world,
            ais,
            checker,
            battle,
            flow: FlowProbe::new(),
            decided: None,
            score_vp,
        };
        session.checker.on_tick(&session.world);
        Ok(session)
    }

    fn think(&mut self) -> Vec<(PlayerId, Vec<SimCommand>)> {
        let mut out = Vec::new();
        for (pid, ai) in self.ais.iter_mut().enumerate() {
            if !ai.thinks_at(self.world.tick) {
                continue;
            }
            let obs = self.world.observe(pid as u8);
            out.push((pid as u8, ai.decide(&obs)));
        }
        out
    }

    fn advance(&mut self) {
        self.world.step();
        self.checker.on_tick(&self.world);
        self.battle.on_tick(&self.world);
        self.flow.on_tick(&self.world);
        if self.decided.is_none()
            && let Some(winner) = self.world.winner_team
        {
            self.decided = Some((self.world.tick, winner));
            self.score_vp = self.world.team_vp;
        }
    }

    fn drive_to(&mut self, target: u64, log: &mut Option<Vec<(u64, PlayerId, SimCommand)>>) {
        while self.world.tick < target {
            let batches = self.think();
            if let Some(log) = log.as_mut() {
                for (pid, cmds) in &batches {
                    for cmd in cmds {
                        log.push((self.world.tick, *pid, cmd.clone()));
                    }
                }
            }
            apply(&mut self.world, &batches);
            self.advance();
        }
    }

    fn report(&mut self, spec: &Spec, secs: f64) -> MatchReport {
        if self.decided.is_none() {
            self.score_vp = self.world.team_vp;
        }
        let seats = self
            .checker
            .players
            .iter()
            .enumerate()
            .map(|(i, seat)| {
                let player = &self.world.players[i];
                let live = self
                    .world
                    .squads
                    .values()
                    .filter(|s| s.owner == player.id && s.models > 0)
                    .count();
                SeatReport {
                    faction: seat.faction,
                    team: seat.team,
                    tier: seat.max_tier,
                    tiers: seat.tiers,
                    mg: seat.mg,
                    at: seat.at,
                    vehicles: seat.vehicles,
                    armor: seat.armor,
                    commander: seat.commander,
                    max_mp: seat.max_mp,
                    max_fuel: seat.max_fuel,
                    end_mp: player.resources.manpower,
                    end_fuel: player.resources.fuel,
                    stuck: seat.stuck,
                    produced: player.squads_produced,
                    live,
                }
            })
            .collect();
        MatchReport {
            name: spec.name.clone(),
            venue: spec.venue.tag().to_string(),
            shape: shape_label(spec.team0.len()).to_string(),
            ticks: self.world.tick,
            hash: self.world.state_hash(),
            score_vp: self.score_vp,
            winner: self.decided.map(|(_, w)| w),
            won_at: self.decided.map(|(t, _)| t),
            seats,
            stuck: self.checker.stuck,
            nans: self.checker.nans,
            bounds: self.checker.bounds,
            popcap_delta: self.checker.popcap_delta,
            hash_check: None,
            replay_ok: None,
            notes: Vec::new(),
            details: std::mem::take(&mut self.checker.details),
            soft: std::mem::take(&mut self.checker.soft),
            battle: self.battle.by_faction(),
            flow: self.flow.counts,
            secs,
        }
    }
}

fn apply(world: &mut SimWorld, batches: &[(PlayerId, Vec<SimCommand>)]) {
    for (pid, cmds) in batches {
        world.apply_commands(*pid, cmds);
    }
}

fn open_world(arena: &Arena<'_>, spec: &Spec) -> Result<SimWorld, String> {
    let map = arena.map(spec.venue)?;
    let setup = SetupRecord::from_spec(spec).to_setup();
    let mut world = SimWorld::from_map_with_setup(map, arena.stats.clone(), &setup);
    world.enrich_world_buildings_from_vfs(arena.vfs);
    world.bake_house_nav();
    world.continue_after_victory = true;
    Ok(world)
}

struct Played {
    report: MatchReport,
    outcome: Outcome,
    replay: RecordedReplay,
}

/// The replay of the match in `world`, played with `commands`.
fn replay_of(
    spec: &Spec,
    world: &SimWorld,
    commands: Vec<(u64, PlayerId, SimCommand)>,
) -> RecordedReplay {
    RecordedReplay {
        version: REPLAY_FORMAT_VERSION,
        name: format!("m74 {} seed {}", spec.name, spec.seed),
        is_autosave: false,
        timestamp_unix: 0,
        map_path: spec.venue.query().to_string(),
        map_name: world.map_name.clone(),
        setup: SetupRecord::from_spec(spec),
        local_player_id: 0,
        total_ticks: world.tick,
        commands,
        player_loadouts: Vec::new(),
    }
}

fn play_core(arena: &Arena<'_>, spec: &Spec, level: u8, record: bool) -> Result<Played, String> {
    let started = Instant::now();
    let mut session = Session::open(arena, spec, level)?;
    let mut log = record.then(Vec::new);
    session.drive_to(spec.ticks, &mut log);
    let outcome = Outcome::of(&session.world);
    let replay = replay_of(spec, &session.world, log.unwrap_or_default());
    let report = session.report(spec, started.elapsed().as_secs_f64());
    Ok(Played {
        report,
        outcome,
        replay,
    })
}

/// Play recorded orders on in `world` until tick `until`; `next` is the first order not given
/// yet.
fn play_on(
    world: &mut SimWorld,
    commands: &[(u64, PlayerId, SimCommand)],
    next: &mut usize,
    until: u64,
) {
    while world.tick < until {
        while let Some((tick, pid, _)) = commands.get(*next).filter(|c| c.0 <= world.tick) {
            let (tick, pid) = (*tick, *pid);
            let start = *next;
            while commands
                .get(*next)
                .is_some_and(|c| c.0 == tick && c.1 == pid)
            {
                *next += 1;
            }
            let batch: Vec<SimCommand> =
                commands[start..*next].iter().map(|c| c.2.clone()).collect();
            world.apply_commands(pid, &batch);
        }
        world.step();
    }
}

fn play_back(arena: &Arena<'_>, spec: &Spec, replay: &RecordedReplay) -> Result<SimWorld, String> {
    let mut world = open_world(arena, spec)?;
    play_on(&mut world, &replay.commands, &mut 0, replay.total_ticks);
    Ok(world)
}

/// Milestone 85: every field of a world at one tick, as digests.
#[derive(PartialEq)]
struct Mark {
    tick: u64,
    hash: u64,
    fields: Vec<(&'static str, usize, u64)>,
}

impl Mark {
    fn of(world: &SimWorld) -> Result<Self, String> {
        Ok(Self {
            tick: world.tick,
            hash: world.state_hash(),
            fields: world.snapshot_field_digests()?,
        })
    }

    /// `Err` names the fields in which `world` is not what the match was at this mark.
    fn hold(&self, world: &SimWorld) -> Result<(), String> {
        let now = Self::of(world)?;
        if now == *self {
            return Ok(());
        }
        let pairs = self.fields.iter().zip(&now.fields);
        let fields: Vec<&str> = pairs.filter(|(a, b)| a != b).map(|(a, _)| a.0).collect();
        Err(format!(
            "drifted by tick {}: hash {:#018x} -> {:#018x}, fields {fields:?}",
            self.tick, self.hash, now.hash
        ))
    }
}

/// Play the orders on from where `world` stands; at every later mark of the trail it has to
/// be what the match was.
fn follow(
    mut world: SimWorld,
    commands: &[(u64, PlayerId, SimCommand)],
    trail: &[Mark],
) -> Result<(), String> {
    let from = world.tick;
    let mut next = commands.partition_point(|c| c.0 < from);
    for mark in trail.iter().filter(|m| m.tick >= from) {
        play_on(&mut world, commands, &mut next, mark.tick);
        mark.hold(&world)?;
    }
    Ok(())
}

/// Milestone 85: one match four times over. The AIs play it, and play it again; its `.oc2rec`
/// bytes are decoded and played back; and three saves are loaded and played on to the end.
fn torture_one(arena: &Arena<'_>, spec: &Spec, level: u8) -> Result<MatchReport, String> {
    let started = Instant::now();
    let mut session = Session::open(arena, spec, level)?;
    let mut log = Some(Vec::new());
    let (mut trail, mut saves) = (Vec::new(), Vec::new());
    for n in 1..=TORTURE_MARKS {
        session.drive_to(spec.ticks * n / TORTURE_MARKS, &mut log);
        trail.push(Mark::of(&session.world)?);
        if TORTURE_SAVES.contains(&n) {
            saves.push((session.world.tick, session.world.snapshot_bytes()?));
        }
    }
    let replay = replay_of(spec, &session.world, log.unwrap_or_default());
    let mut report = session.report(spec, 0.0);

    let mut again = Session::open(arena, spec, level)?;
    for mark in &trail {
        again.drive_to(mark.tick, &mut None);
        mark.hold(&again.world)
            .map_err(|e| format!("the AIs played it again: {e}"))?;
    }
    drop(again);
    report.hash_check = Some(report.hash);

    let bytes = replay.to_bytes()?;
    let loaded = RecordedReplay::from_bytes(&bytes)?;
    if loaded != replay {
        return Err("oc2rec bytes were not a lossless round trip".into());
    }
    follow(open_world(arena, spec)?, &loaded.commands, &trail)
        .map_err(|e| format!("the replay: {e}"))?;
    report.replay_ok = Some(true);
    for (tick, save) in &saves {
        let world = SimWorld::from_snapshot_bytes(save)?;
        follow(world, &loaded.commands, &trail)
            .map_err(|e| format!("the save of tick {tick}: {e}"))?;
    }
    report.notes.push(format!(
        "torture PASS: played again, replayed ({} orders, {} bytes) and loaded at {:?}, {} fields \
         identical at {} marks",
        loaded.commands.len(),
        bytes.len(),
        saves.iter().map(|s| s.0).collect::<Vec<_>>(),
        trail[0].fields.len(),
        trail.len()
    ));
    report.secs = started.elapsed().as_secs_f64();
    Ok(report)
}

fn replay_round_trip(arena: &Arena<'_>, spec: &Spec, played: &Played) -> Result<String, String> {
    if played.replay.commands.is_empty() {
        return Err("replay recorded no commands".into());
    }
    let bytes = played.replay.to_bytes()?;
    let loaded = RecordedReplay::from_bytes(&bytes)?;
    if loaded != played.replay {
        return Err("oc2rec bytes were not a lossless round trip".into());
    }
    let world = play_back(arena, spec, &loaded)?;
    let got = Outcome::of(&world);
    if got != played.outcome {
        return Err(format!(
            "replay FAIL hash {:#018x} -> {:#018x}, VP {:?} -> {:?}, tick {} -> {}",
            played.outcome.hash, got.hash, played.outcome.vp, got.vp, played.outcome.tick, got.tick
        ));
    }
    Ok(format!(
        "replay PASS ({} commands, {} bytes, hash {:#018x})",
        loaded.commands.len(),
        bytes.len(),
        got.hash
    ))
}

fn play_one(arena: &Arena<'_>, spec: &Spec, flags: &Flags) -> Result<MatchReport, String> {
    if flags.torture {
        return torture_one(arena, spec, flags.level);
    }
    let started = Instant::now();
    let played = play_core(arena, spec, flags.level, flags.replay)?;
    let second_hash = if flags.determinism {
        Some(play_core(arena, spec, flags.level, false)?.report.hash)
    } else {
        None
    };
    let replay_result = if flags.replay {
        Some(replay_round_trip(arena, spec, &played))
    } else {
        None
    };
    let mut report = played.report;
    if let Some(again) = second_hash {
        report.hash_check = Some(again);
        if again == report.hash {
            report
                .notes
                .push(format!("determinism PASS ({:#018x})", report.hash));
        } else {
            report.details.push(format!(
                "determinism FAIL {:#018x} != {again:#018x}",
                report.hash
            ));
        }
    }
    if let Some(result) = replay_result {
        match result {
            Ok(line) => {
                report.replay_ok = Some(true);
                report.notes.push(line);
            }
            Err(err) => {
                report.replay_ok = Some(false);
                report.details.push(err);
            }
        }
    }
    report.secs = started.elapsed().as_secs_f64();
    Ok(report)
}

fn job_count(requested: usize, specs: &[Spec]) -> usize {
    if specs.is_empty() {
        return 1;
    }
    let heavy = specs.iter().filter(|s| s.team0.len() >= 4).count() > 2;
    let auto = thread::available_parallelism().map_or(4, |n| n.get());
    let n = if requested == 0 { auto } else { requested };
    let cap = if heavy { 4 } else { 8 };
    n.clamp(1, cap).min(specs.len())
}

fn run_parallel_jobs(
    arena: &Arena<'_>,
    specs: &[Spec],
    flags: &Flags,
    jobs: usize,
) -> Vec<Result<MatchReport, String>> {
    let n = specs.len();
    let slots: Mutex<Vec<Option<Result<MatchReport, String>>>> =
        Mutex::new((0..n).map(|_| None).collect());
    let next = AtomicUsize::new(0);
    let jobs = jobs.max(1).min(n.max(1));
    thread::scope(|scope| {
        for _ in 0..jobs {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(spec) = specs.get(i) else {
                        break;
                    };
                    let result = play_one(arena, spec, flags);
                    if let Ok(report) = &result {
                        println!("  done {}/{} {}", i + 1, n, report.line());
                    } else if let Err(err) = &result {
                        println!("  FAIL {}/{} {}: {err}", i + 1, n, spec.name);
                    }
                    let _ = std::io::stdout().flush();
                    let mut guard = slots.lock().expect("result lock");
                    guard[i] = Some(result);
                }
            });
        }
    });
    let mut guard = slots.lock().expect("result lock");
    guard
        .iter_mut()
        .map(|s| s.take().expect("slot filled"))
        .collect()
}

/// Whether any top-level field of the two worlds encodes differently.
fn drifted_fields(a: &SimWorld, b: &SimWorld) -> bool {
    match (a.snapshot_field_digests(), b.snapshot_field_digests()) {
        (Ok(left), Ok(right)) => left != right,
        _ => true,
    }
}

fn explain_mismatch(a: &SimWorld, b: &SimWorld) -> String {
    let mut lines = Vec::new();
    if let Some(unit) = first_unit_delta(a, b) {
        lines.push(unit);
    }
    match (a.snapshot_field_digests(), b.snapshot_field_digests()) {
        (Ok(left), Ok(right)) => {
            let right_map: BTreeMap<&str, (usize, u64)> =
                right.into_iter().map(|(n, sz, h)| (n, (sz, h))).collect();
            for (name, size, hash) in &left {
                match right_map.get(*name) {
                    None => lines.push(format!("field {name} missing on restored")),
                    Some((size2, hash2)) if size2 != size || hash2 != hash => {
                        lines.push(format!(
                            "field {name}: {size} bytes {hash:#x} vs {size2} bytes {hash2:#x}"
                        ));
                    }
                    _ => {}
                }
            }
            for name in right_map.keys() {
                if !left.iter().any(|(n, _, _)| n == name) {
                    lines.push(format!("field {name} only on restored"));
                }
            }
        }
        (Err(err), _) | (_, Err(err)) => lines.push(format!("field digests: {err}")),
    }
    if lines.is_empty() {
        lines.push(format!(
            "state_hash {:#018x} != {:#018x} with no top-level field digest change",
            a.state_hash(),
            b.state_hash()
        ));
    }
    lines.truncate(12);
    lines.join("\n")
}

fn first_unit_delta(a: &SimWorld, b: &SimWorld) -> Option<String> {
    if a.tick != b.tick {
        return Some(format!("tick {} vs {}", a.tick, b.tick));
    }
    if a.team_vp != b.team_vp {
        return Some(format!("VP {:?} vs {:?}", a.team_vp, b.team_vp));
    }
    if a.winner_team != b.winner_team {
        return Some(format!("winner {:?} vs {:?}", a.winner_team, b.winner_team));
    }
    for (pa, pb) in a.players.iter().zip(&b.players) {
        if pa.resources.manpower.to_bits() != pb.resources.manpower.to_bits()
            || pa.resources.fuel.to_bits() != pb.resources.fuel.to_bits()
            || pa.resources.munitions.to_bits() != pb.resources.munitions.to_bits()
        {
            return Some(format!(
                "P{} {:?} resources MP {:.4}/{:.4} fuel {:.4}/{:.4} mun {:.4}/{:.4}",
                pa.id,
                pa.faction,
                pa.resources.manpower,
                pb.resources.manpower,
                pa.resources.fuel,
                pb.resources.fuel,
                pa.resources.munitions,
                pb.resources.munitions
            ));
        }
    }
    if a.squads.len() != b.squads.len() {
        return Some(format!(
            "squad count {} vs {}",
            a.squads.len(),
            b.squads.len()
        ));
    }
    for (id, sa) in &a.squads {
        let Some(sb) = b.squads.get(id) else {
            return Some(format!("squad {id} missing after restore"));
        };
        if sa.x.to_bits() != sb.x.to_bits() || sa.z.to_bits() != sb.z.to_bits() {
            return Some(format!(
                "squad {id} '{}' pos ({:.5},{:.5}) vs ({:.5},{:.5})",
                sa.display_name, sa.x, sa.z, sb.x, sb.z
            ));
        }
        if sa.current_model_hp.to_bits() != sb.current_model_hp.to_bits() || sa.models != sb.models
        {
            return Some(format!(
                "squad {id} '{}' hp {:.4}/{:.4} models {}/{}",
                sa.display_name, sa.current_model_hp, sb.current_model_hp, sa.models, sb.models
            ));
        }
    }
    None
}

struct SaveLoadReport {
    name: String,
    checkpoint: u64,
    end: u64,
    snapshot_ok: bool,
    json_note: String,
    detail: String,
}

impl SaveLoadReport {
    fn line(&self) -> String {
        let snap = if self.snapshot_ok {
            "snapshot bit-identical"
        } else {
            "SNAPSHOT DRIFT"
        };
        format!(
            "{} checkpoint {} -> {}: {snap}, {}",
            self.name, self.checkpoint, self.end, self.json_note
        )
    }
}

fn json_restore(world: &SimWorld) -> Result<SimWorld, String> {
    let bytes = serde_json::to_vec(world).map_err(|e| format!("serde_json encode: {e}"))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("serde_json decode: {e}"))
}

fn save_load_one(
    arena: &Arena<'_>,
    spec: &Spec,
    level: u8,
    checkpoint: u64,
    end: u64,
) -> Result<SaveLoadReport, String> {
    let mut session = Session::open(arena, spec, level)?;
    session.drive_to(checkpoint, &mut None);
    let live_hash = session.world.state_hash();
    let bytes = session
        .world
        .snapshot_bytes()
        .map_err(|e| format!("snapshot encode: {e}"))?;
    let mut restored =
        SimWorld::from_snapshot_bytes(&bytes).map_err(|e| format!("snapshot decode: {e}"))?;
    let name = format!("{} @{}", spec.name, checkpoint);
    if restored.state_hash() != live_hash {
        return Ok(SaveLoadReport {
            name,
            checkpoint,
            end,
            snapshot_ok: false,
            json_note: "not run".to_string(),
            detail: format!(
                "snapshot hash diverged immediately at tick {checkpoint}\n{}",
                explain_mismatch(&session.world, &restored)
            ),
        });
    }
    let (json_world, json_err) = match json_restore(&session.world) {
        Ok(world) => (Some(world), None),
        Err(err) => (None, Some(err)),
    };
    let mut json_note = match (&json_world, &json_err) {
        (Some(world), _) if world.state_hash() == live_hash => {
            "json immediate hash matches".to_string()
        }
        (Some(world), _) => format!(
            "JSON DRIFT at tick {checkpoint}\n{}",
            explain_mismatch(&session.world, world)
        ),
        (None, Some(err)) => format!("json error: {err}"),
        (None, None) => "json skipped".to_string(),
    };
    let json_live = json_world.filter(|w| w.state_hash() == live_hash);
    let mut json_world = json_live;
    let mut diverged = None;
    // Milestone 85: `state_hash` does not cover everything a tick works from. A part of the
    // world the snapshot loses shows here at once, not when a shot goes another way minutes
    // later: every field, each tick for eight seconds, then every five seconds.
    let mut hidden: Option<String> = None;
    while session.world.tick < end {
        let batches = session.think();
        apply(&mut session.world, &batches);
        apply(&mut restored, &batches);
        if let Some(json) = json_world.as_mut() {
            apply(json, &batches);
        }
        session.advance();
        restored.step();
        if let Some(json) = json_world.as_mut() {
            json.step();
        }
        let since = session.world.tick - checkpoint;
        if hidden.is_none()
            && (since <= 64 || since.is_multiple_of(40))
            && drifted_fields(&session.world, &restored)
        {
            hidden = Some(format!(
                "a field the state hash does not cover drifted at tick {}\n{}",
                session.world.tick,
                explain_mismatch(&session.world, &restored)
            ));
        }
        if session.world.state_hash() != restored.state_hash() {
            diverged = Some(session.world.tick);
            break;
        }
        let json_drifted = json_world
            .as_ref()
            .is_some_and(|json| json.state_hash() != session.world.state_hash());
        if json_drifted {
            if let Some(json) = json_world.as_ref() {
                json_note = format!(
                    "JSON DRIFT at tick {}\n{}",
                    session.world.tick,
                    explain_mismatch(&session.world, json)
                );
            }
            json_world = None;
        }
    }
    if let Some(tick) = diverged {
        return Ok(SaveLoadReport {
            name,
            checkpoint,
            end,
            snapshot_ok: false,
            json_note,
            detail: format!(
                "{}snapshot hash diverged at tick {tick}\n{}",
                hidden.map_or(String::new(), |h| h + "\n"),
                explain_mismatch(&session.world, &restored)
            ),
        });
    }
    if json_world.is_some() {
        json_note = "json bit-identical".to_string();
    }
    Ok(SaveLoadReport {
        name,
        checkpoint,
        end,
        snapshot_ok: hidden.is_none(),
        json_note,
        detail: hidden.unwrap_or_default(),
    })
}

struct FactionRow {
    seats: u32,
    wins: u32,
    leads: u32,
    tier_sum: u32,
    max_tier: u8,
    tiers: [bool; 5],
    mg: u32,
    at: u32,
    vehicles: u32,
    armor: u32,
    commander: u32,
    max_mp: f32,
    max_fuel: f32,
    end_mp: f32,
    end_fuel: f32,
    produced: u32,
    live: u32,
    stuck: u32,
}

impl FactionRow {
    fn new() -> Self {
        Self {
            seats: 0,
            wins: 0,
            leads: 0,
            tier_sum: 0,
            max_tier: 0,
            tiers: [false; 5],
            mg: 0,
            at: 0,
            vehicles: 0,
            armor: 0,
            commander: 0,
            max_mp: 0.0,
            max_fuel: 0.0,
            end_mp: 0.0,
            end_fuel: 0.0,
            produced: 0,
            live: 0,
            stuck: 0,
        }
    }
}

fn tally(reports: &[MatchReport]) -> [FactionRow; 5] {
    let mut rows = [
        FactionRow::new(),
        FactionRow::new(),
        FactionRow::new(),
        FactionRow::new(),
        FactionRow::new(),
    ];
    for report in reports {
        for seat in &report.seats {
            let row = &mut rows[faction_index(seat.faction)];
            row.seats += 1;
            if report.winner == Some(seat.team) {
                row.wins += 1;
            }
            let other = 1 - usize::from(seat.team.min(1));
            let mine = usize::from(seat.team.min(1));
            if report.score_vp[mine] > report.score_vp[other] {
                row.leads += 1;
            }
            row.tier_sum += u32::from(seat.tier);
            row.max_tier = row.max_tier.max(seat.tier);
            for (i, on) in seat.tiers.iter().enumerate() {
                row.tiers[i] |= *on;
            }
            row.mg += seat.mg;
            row.at += seat.at;
            row.vehicles += seat.vehicles;
            row.armor += seat.armor;
            row.commander += seat.commander;
            row.max_mp = row.max_mp.max(seat.max_mp);
            row.max_fuel = row.max_fuel.max(seat.max_fuel);
            row.end_mp += seat.end_mp;
            row.end_fuel += seat.end_fuel;
            row.produced += seat.produced;
            row.live += seat.live as u32;
            row.stuck += seat.stuck;
        }
    }
    rows
}

fn tier_bits(tiers: [bool; 5]) -> String {
    (1..=4)
        .filter(|&t| tiers[t as usize])
        .map(|t| format!("T{t}"))
        .collect::<Vec<_>>()
        .join("+")
}

fn anomalies(reports: &[MatchReport]) -> Vec<String> {
    if reports.iter().all(|r| r.ticks < 4_800) {
        return Vec::new();
    }
    let rows = tally(reports);
    let mut out = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        if row.seats == 0 {
            continue;
        }
        let faction = FACTIONS[i];
        let name = short(faction);
        let goal = tier_goal(faction);
        if row.max_tier < goal {
            out.push(format!(
                "{name} tech stall: max tier T{} (goal T{goal}), built [{}]",
                row.max_tier,
                tier_bits(row.tiers)
            ));
        }
        if row.mg == 0 {
            out.push(format!("{name} trained no machine guns"));
        }
        if row.at == 0 {
            out.push(format!("{name} trained no AT guns"));
        }
        if row.vehicles == 0 {
            out.push(format!("{name} trained no vehicles"));
        }
        if row.armor == 0 {
            out.push(format!("{name} trained no armor"));
        }
        if row.commander == 0 {
            out.push(format!("{name} never used a commander ability"));
        }
        if row.max_mp > FLOAT_MP && row.max_tier < 2 {
            out.push(format!(
                "{name} floated {:.0} MP without reaching T2",
                row.max_mp
            ));
        }
    }
    for report in reports {
        for note in &report.soft {
            out.push(format!("{}: {note}", report.name));
        }
    }
    out
}

fn render_factions(reports: &[MatchReport]) -> String {
    let rows = tally(reports);
    let mut text = String::from(
        "faction seats wins vp_leads   win%  avgT maxT tiers         mg   at  veh  arm cmdr  maxMP maxFuel avgMP avgFuel built live stuck\n",
    );
    for (i, row) in rows.iter().enumerate() {
        if row.seats == 0 {
            continue;
        }
        let win = 100.0 * f64::from(row.wins) / f64::from(row.seats);
        let avg = f64::from(row.tier_sum) / f64::from(row.seats);
        let seats = row.seats as f32;
        text.push_str(&format!(
            "{:<7} {:>5} {:>4} {:>8} {:>6.1}% {:>5.2} {:>4} {:<12} {:>4} {:>4} {:>4} {:>4} {:>4} {:>6.0} {:>7.0} {:>5.0} {:>7.0} {:>5} {:>4} {:>5}\n",
            short(FACTIONS[i]),
            row.seats,
            row.wins,
            row.leads,
            win,
            avg,
            row.max_tier,
            tier_bits(row.tiers),
            row.mg,
            row.at,
            row.vehicles,
            row.armor,
            row.commander,
            row.max_mp,
            row.max_fuel,
            row.end_mp / seats,
            row.end_fuel / seats,
            row.produced,
            row.live,
            row.stuck
        ));
    }
    text
}

/// Milestone 85: squads and vehicles lost, time in cover, blasts taken, gun facing and tech
/// times per army, and how smoothly everyone walked.
fn render_quality(reports: &[MatchReport]) -> String {
    let mut sums: Vec<BattleCounts> = vec![BattleCounts::default(); FACTIONS.len()];
    let mut flow = FlowCounts::default();
    for report in reports {
        for (faction, counts) in &report.battle {
            sums[faction_index(*faction)].add(counts);
        }
        flow.add(&report.flow);
    }
    let mut text = format!("{}\n", BattleCounts::header());
    let mut all = BattleCounts::default();
    let played = || {
        FACTIONS
            .iter()
            .zip(&sums)
            .filter(|(_, counts)| counts.seats > 0)
    };
    for (faction, counts) in played() {
        text.push_str(&format!("{}\n", counts.line(short(*faction))));
        all.add(counts);
    }
    text.push_str(&format!(
        "{}\n\n{}\n",
        all.line("ALL"),
        BattleCounts::tech_header()
    ));
    for (faction, counts) in played() {
        text.push_str(&format!("{}\n", counts.tech_line(short(*faction))));
    }
    text.push_str(&format!(
        "\n{}\n{}\n",
        FlowCounts::header(),
        flow.line("all matches")
    ));
    text
}

struct Out {
    text: String,
    failures: usize,
}

impl Out {
    fn new() -> Self {
        Self {
            text: String::new(),
            failures: 0,
        }
    }

    fn push(&mut self, line: impl AsRef<str>) {
        self.text.push_str(line.as_ref());
        if !self.text.ends_with('\n') {
            self.text.push('\n');
        }
    }

    fn report(&mut self, report: &MatchReport) {
        self.push(report.line());
        for note in &report.notes {
            self.push(format!("    {note}"));
        }
        for detail in &report.details {
            self.push(format!("    ! {detail}"));
        }
        for note in &report.soft {
            self.push(format!("    note: {note}"));
        }
        if !report.hard_ok() {
            self.failures += 1;
        }
    }

    fn finish(mut self) -> Result<String, String> {
        self.push(format!("hard failures: {}", self.failures));
        if self.failures == 0 {
            Ok(self.text)
        } else {
            Err(self.text)
        }
    }
}

fn header(level: u8, seed: u64) -> String {
    format!(
        "M74 tournament  seed {seed}  AI L{level} equal on every seat (zero resource cheats)\n\
         maps: 1v1 {langres} `{lq}`, 2v2 {minsk} `{mq}`, 4v4 {redball} `{rq}`\n\
         matrix: pairings 01-09 Langreskaya 1v1, 10-17 Minsk Pocket 2v2, 18-25 Red Ball Express 4v4\n",
        langres = Venue::Langres.title(),
        lq = Venue::Langres.query(),
        minsk = Venue::Minsk.title(),
        mq = Venue::Minsk.query(),
        redball = Venue::RedBall.title(),
        rq = Venue::RedBall.query(),
    )
}

/// Run the requested tournament phases. The `Ok`/`Err` string is the full report.
/// Progress lines are also printed as each match finishes.
pub fn execute(vfs: &Vfs, opts: &TournamentOpts) -> Result<String, String> {
    let level = opts.level.clamp(1, 20);
    let mut arena = Arena::new(vfs);
    let mut out = Out::new();
    out.push(header(level, opts.seed));
    if opts.is_smoke() {
        let ticks = if opts.ticks == 0 {
            SMOKE_TICKS
        } else {
            opts.ticks
        };
        run_smoke(&mut arena, &mut out, opts.seed, level, ticks)?;
        return out.finish();
    }
    if opts.full || opts.matrix {
        let ticks = if opts.ticks == 0 {
            FULL_MATRIX_TICKS
        } else {
            opts.ticks
        };
        run_listed(
            &mut arena,
            &mut out,
            "5x5 matrix",
            matrix_specs(opts.seed, ticks),
            opts,
            &Flags {
                determinism: false,
                replay: false,
                torture: false,
                level,
            },
        )?;
    }
    if opts.full || opts.stress {
        let ticks = if opts.ticks == 0 || opts.full {
            STRESS_TICKS
        } else {
            opts.ticks
        };
        run_listed(
            &mut arena,
            &mut out,
            "determinism and oc2rec",
            stress_specs(opts.seed, ticks),
            opts,
            &Flags {
                determinism: true,
                replay: true,
                torture: false,
                level,
            },
        )?;
    }
    if opts.full || opts.save_load {
        let (marks, end) = save_plan(opts);
        run_save_load(&mut arena, &mut out, opts, level, &marks, end)?;
    }
    if opts.torture {
        let ticks = if opts.ticks == 0 {
            FULL_MATRIX_TICKS
        } else {
            opts.ticks
        };
        for (seed, level) in torture_seeds(opts) {
            run_listed(
                &mut arena,
                &mut out,
                &format!("torture seed {seed} L{level}"),
                torture_specs(seed, ticks),
                opts,
                &Flags {
                    determinism: false,
                    replay: false,
                    torture: true,
                    level,
                },
            )?;
        }
    }
    out.finish()
}

fn save_plan(opts: &TournamentOpts) -> (Vec<u64>, u64) {
    if opts.full || opts.ticks == 0 || opts.ticks >= SAVE_END {
        (SAVE_MARKS.to_vec(), SAVE_END)
    } else {
        let end = opts.ticks.max(3);
        let a = (end / 3).max(1);
        let b = (2 * end / 3).max(a + 1);
        (vec![a, b], end)
    }
}

fn run_smoke(
    arena: &mut Arena<'_>,
    out: &mut Out,
    seed: u64,
    level: u8,
    ticks: u64,
) -> Result<(), String> {
    let spec = spec(
        "smoke SOV vs OST",
        Venue::Langres,
        &[Faction::Soviet],
        &[Faction::Wehrmacht],
        seed,
        ticks,
    );
    arena.ensure(spec.venue)?;
    out.push(format!(
        "smoke: {ticks} ticks, determinism, .oc2rec, save/load 48 -> 96"
    ));
    let flags = Flags {
        determinism: true,
        replay: true,
        torture: false,
        level,
    };
    match play_one(arena, &spec, &flags) {
        Ok(report) => out.report(&report),
        Err(err) => {
            out.failures += 1;
            out.push(format!("FAIL {}: {err}", spec.name));
        }
    }
    let mark = (ticks / 4).max(16);
    let end = (ticks / 2).max(mark + 8);
    match save_load_one(arena, &spec, level, mark, end) {
        Ok(saved) => push_save(out, &saved),
        Err(err) => {
            out.failures += 1;
            out.push(format!("FAIL save/load: {err}"));
        }
    }
    Ok(())
}

fn run_listed(
    arena: &mut Arena<'_>,
    out: &mut Out,
    title: &str,
    specs: Vec<Spec>,
    opts: &TournamentOpts,
    flags: &Flags,
) -> Result<(), String> {
    let specs = keep(specs, opts.only.as_deref());
    if specs.is_empty() {
        return Err(format!("no matchups matched {:?}", opts.only));
    }
    arena.ensure_all(&specs)?;
    let jobs = job_count(opts.jobs, &specs);
    out.push(format!(
        "{title}: {} match(es), {} ticks, {jobs} jobs",
        specs.len(),
        specs.first().map(|s| s.ticks).unwrap_or(0)
    ));
    let results = run_parallel_jobs(arena, &specs, flags, jobs);
    let mut ok_reports = Vec::new();
    for (spec, result) in specs.iter().zip(results) {
        match result {
            Ok(report) => ok_reports.push(report),
            Err(err) => {
                out.failures += 1;
                out.push(format!("FAIL {}: {err}", spec.name));
            }
        }
    }
    out.push("");
    for report in &ok_reports {
        out.report(report);
    }
    if title.starts_with("5x5") {
        out.push("");
        out.push(render_factions(&ok_reports));
        out.push(render_quality(&ok_reports));
        let notes = anomalies(&ok_reports);
        if notes.is_empty() {
            out.push(
                "tech check: every faction that played a 10-minute-or-longer match reached its top tier and fielded MGs, AT, vehicles, armor, and a commander ability",
            );
        } else {
            out.push("anomalies:");
            for note in notes {
                out.push(format!("  - {note}"));
            }
        }
    }
    Ok(())
}

fn run_save_load(
    arena: &mut Arena<'_>,
    out: &mut Out,
    opts: &TournamentOpts,
    level: u8,
    marks: &[u64],
    end: u64,
) -> Result<(), String> {
    let specs = keep(save_specs(opts.seed), opts.only.as_deref());
    if specs.is_empty() {
        return Err(format!("no save/load matchups matched {:?}", opts.only));
    }
    arena.ensure_all(&specs)?;
    out.push(format!(
        "save/load: {} match(es), checkpoints {:?}, both worlds continue to tick {end} on identical AI commands",
        specs.len(),
        marks
    ));
    for spec in &specs {
        for &mark in marks {
            if mark >= end {
                continue;
            }
            println!("  save/load {} checkpoint {mark}", spec.name);
            let _ = std::io::stdout().flush();
            match save_load_one(arena, spec, level, mark, end) {
                Ok(saved) => push_save(out, &saved),
                Err(err) => {
                    out.failures += 1;
                    out.push(format!("FAIL {} @{mark}: {err}", spec.name));
                }
            }
        }
    }
    Ok(())
}

fn push_save(out: &mut Out, saved: &SaveLoadReport) {
    out.push(saved.line());
    if !saved.detail.is_empty() {
        for line in saved.detail.lines() {
            out.push(format!("    {line}"));
        }
    }
    if !saved.snapshot_ok {
        out.failures += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mount() -> Option<Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        poz2_vfs::Vfs::mount(&dir, "english").ok()
    }

    #[test]
    fn matrix_is_every_faction_pairing_on_the_three_maps() {
        let specs = matrix_specs(42, 100);
        assert_eq!(specs.len(), 25);
        for faction in FACTIONS {
            let home = specs.iter().filter(|s| s.team0[0] == faction).count();
            let away = specs.iter().filter(|s| s.team1[0] == faction).count();
            assert_eq!(home, 5, "{}", short(faction));
            assert_eq!(away, 5, "{}", short(faction));
        }
        assert!(
            specs
                .iter()
                .any(|s| s.team0[0] == Faction::Soviet && s.team1[0] == Faction::Soviet)
        );
        assert!(
            specs
                .iter()
                .any(|s| s.team0[0] == Faction::Wehrmacht && s.team1[0] == Faction::Okw)
        );
        assert!(
            specs
                .iter()
                .any(|s| s.team0[0] == Faction::British && s.team1[0] == Faction::UsForces)
        );
        assert!(
            specs
                .iter()
                .take(9)
                .all(|s| s.venue == Venue::Langres && s.team0.len() == 1)
        );
        assert!(
            specs
                .iter()
                .skip(9)
                .take(8)
                .all(|s| s.venue == Venue::Minsk && s.team0.len() == 2)
        );
        assert!(
            specs
                .iter()
                .skip(17)
                .all(|s| s.venue == Venue::RedBall && s.team0.len() == 4)
        );
    }

    #[test]
    fn stress_covers_every_faction_mirrors_and_4v4() {
        let specs = stress_specs(7, 50);
        for faction in FACTIONS {
            assert!(
                specs
                    .iter()
                    .any(|s| s.team0.contains(&faction) || s.team1.contains(&faction)),
                "{}",
                short(faction)
            );
        }
        assert!(
            specs
                .iter()
                .any(|s| s.team0 == [Faction::Soviet] && s.team1 == [Faction::Soviet])
        );
        assert!(specs.iter().any(|s| {
            s.team0.contains(&Faction::British)
                && s.team0.contains(&Faction::UsForces)
                && s.venue == Venue::Minsk
        }));
        assert!(specs.iter().any(|s| {
            s.team0.contains(&Faction::Wehrmacht)
                && s.team0.contains(&Faction::Okw)
                && s.venue == Venue::Minsk
        }));
        let big = specs
            .iter()
            .find(|s| s.venue == Venue::RedBall)
            .expect("4v4");
        assert_eq!(big.team0.len(), 4);
        assert_eq!(big.team1.len(), 4);
    }

    #[test]
    fn smoke_determinism_replay_and_save_load() {
        let Some(vfs) = mount() else {
            eprintln!("m74 smoke skipped: Company of Heroes 2 is not installed");
            return;
        };
        let text = execute(&vfs, &TournamentOpts::smoke_opts()).expect("smoke");
        assert!(text.contains("determinism PASS"), "{text}");
        assert!(text.contains("replay PASS"), "{text}");
        assert!(text.contains("snapshot bit-identical"), "{text}");
        assert!(text.contains("hard failures: 0"), "{text}");
    }

    /// Every army, mirrors, two and four a side, at four seeds and four AI levels.
    #[test]
    fn torture_plays_every_army_at_four_seeds_and_levels() {
        let seeds = torture_seeds(&TournamentOpts::default());
        assert_eq!(seeds, [(42, 10), (142, 20), (242, 15), (342, 5)]);
        let specs = torture_specs(142, 9_600);
        assert_eq!(specs[0].team0.len(), 4, "the longest match first");
        for faction in FACTIONS {
            let plays = |s: &&Spec| s.team0.contains(&faction) || s.team1.contains(&faction);
            assert!(
                specs.iter().filter(plays).count() >= 4,
                "{}",
                short(faction)
            );
        }
        let own: BTreeSet<u64> = specs.iter().map(|s| s.seed).collect();
        assert_eq!(own.len(), specs.len(), "every match has a seed of its own");
        let marks: Vec<u64> = (1..=TORTURE_MARKS)
            .map(|n| 9_600 * n / TORTURE_MARKS)
            .collect();
        assert_eq!((marks[0], marks[23]), (400, 9_600));
        assert_eq!(
            TORTURE_SAVES.map(|n| marks[n as usize - 1]),
            [1_200, 4_000, 7_600]
        );
    }

    /// The first field that differs is named, whether the state hash covers it or not.
    #[test]
    fn a_mark_names_what_drifted() {
        let Some(vfs) = mount() else {
            return;
        };
        let mut arena = Arena::new(&vfs);
        let spec = stress_specs(42, 100).swap_remove(0);
        arena.ensure(spec.venue).expect("map");
        let mut world = open_world(&arena, &spec).expect("world");
        let mark = Mark::of(&world).expect("mark");
        assert_eq!(mark.hold(&world), Ok(()));
        world.players[0].resources.munitions += 1.0;
        let drift = mark.hold(&world).expect_err("a munition more");
        assert!(drift.contains("players"), "{drift}");
        let trail = [mark];
        assert!(follow(world, &[], &trail).is_err());
    }

    /// Two seeds and two AI levels over a quarter of a minute, in every test run.
    #[test]
    fn short_torture_is_clean() {
        let Some(vfs) = mount() else {
            return;
        };
        let opts = TournamentOpts {
            ticks: 120,
            torture: true,
            seeds: 2,
            only: Some("torture U".into()),
            ..TournamentOpts::default()
        };
        let text = execute(&vfs, &opts).expect("torture");
        assert_eq!(text.matches("torture PASS").count(), 6, "{text}");
        assert!(text.contains("hard failures: 0"), "{text}");
    }

    #[test]
    #[ignore = "forty 20-minute matches, each played, repeated, replayed and loaded three times"]
    fn full_torture() {
        let Some(vfs) = mount() else {
            return;
        };
        let opts = TournamentOpts {
            torture: true,
            ..TournamentOpts::default()
        };
        execute(&vfs, &opts).expect("torture");
    }

    #[test]
    #[ignore = "20-minute 5x5 faction matrix"]
    fn full_matrix() {
        let Some(vfs) = mount() else {
            return;
        };
        let opts = TournamentOpts {
            matrix: true,
            ..TournamentOpts::default()
        };
        execute(&vfs, &opts).expect("matrix");
    }

    #[test]
    #[ignore = "faction, mirror-team and 4v4 determinism plus oc2rec"]
    fn full_stress() {
        let Some(vfs) = mount() else {
            return;
        };
        let opts = TournamentOpts {
            stress: true,
            ..TournamentOpts::default()
        };
        execute(&vfs, &opts).expect("stress");
    }

    #[test]
    #[ignore = "mid-match save/load from tick 2400 and 4800 through 7200"]
    fn full_save_load() {
        let Some(vfs) = mount() else {
            return;
        };
        let opts = TournamentOpts {
            save_load: true,
            ..TournamentOpts::default()
        };
        execute(&vfs, &opts).expect("save/load");
    }
}
