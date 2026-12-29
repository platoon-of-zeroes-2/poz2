//! Rejoin fuzzer: whole 2v2, 3v3 and 4v4 matches of the real simulation, with players
//! dropping, coming back, handing their army to the AI and taking it back while they fight.
//!
//! One [`SessionCore`] and one client per seat run against a made-up network with latency,
//! jitter and bandwidth ([`Match`]). Every frame crosses it as the JSON it is on a real line, each
//! direction of a connection keeps its order, and time is a counter, so a seed always plays the
//! same match. A world that belongs to no client (the reference) plays the ticks the server
//! sealed; every client must stand at the reference's `state_hash` after every single tick.
//!
//! The quick tests use an open field made here and run in every `cargo test -p poz2-net`. The
//! long sweep (`sweep`, ignored) plays the ranked maps of a local Company of Heroes 2 install;
//! `poz2 fuzz-rejoin` runs it and explains its settings, the `POZ2_FUZZ_*` variables. A failure
//! names the seed that repeats it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use poz2_map::{CoverGrid, Heightfield, MapPoint, ScenarioInfo, ScenarioMap};
use poz2_net::{
    ConnId, GamePeer, GameServer, MAX_FRAME_BYTES, NetMessage, NetMsg, Outbound, PeerConfig, PeerEvent,
    PrivateEloStore, ResumePoint, ResyncBase, SeatStatus, ServerEvent, SessionConfig, SessionCore, SessionLobby,
    SessionPhase, TeamSize, TickBundle, ranked_map_pool,
};
use poz2_sim::{ArmyStatsDb, Faction, MatchSetup, PlayerController, SimCommand, SimWorld, SquadId, SquadRole, TacticalAiController};

/// Virtual milliseconds the server and the clients advance at a time.
const STEP_MS: u64 = 25;
/// One simulation tick (8 Hz).
const TICK_MS: u64 = 125;
/// How long after the last fault everybody has to be back in step.
const SETTLE_MS: u64 = 60_000;

// ---- chance --------------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Rng(u64);

impl Rng {
    /// A stream of its own for `salt`, so that one part drawing more does not shift the others.
    fn new(seed: u64, salt: u64) -> Self {
        Self(seed ^ salt.wrapping_mul(0x9E37_79B9_7F4A_7C15))
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// `from..to`; `from` when the range is empty.
    fn within(&mut self, from: u64, to: u64) -> u64 {
        from + self.next() % to.saturating_sub(from).max(1)
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.next().is_multiple_of(n)
    }

    fn metres(&mut self, half: f32) -> f32 {
        (self.next() % 20_001) as f32 / 10_000.0 * half - half
    }

    fn pick<'a, T>(&mut self, list: &'a [T]) -> Option<&'a T> {
        (!list.is_empty()).then(|| &list[self.next() as usize % list.len()])
    }
}

// ---- the battlefield -----------------------------------------------------------------------

/// What a match is fought on.
#[derive(Clone)]
struct Ground {
    name: String,
    map: ScenarioMap,
    stats: ArmyStatsDb,
    houses: Option<Arc<poz2_vfs::Vfs>>,
}

/// An open field: two rows of starts 110 m apart, points between them, some cover.
fn field(seats: usize) -> Ground {
    let point = |x: f32, y: f32, owner_id: i32, name: &str| MapPoint { x, y, owner_id, ebp_name: name.into() };
    let per_side = seats / 2;
    let mut points = Vec::new();
    for side in 0..2 {
        for k in 0..per_side {
            let x = if side == 0 { -55.0 } else { 55.0 };
            let y = (k as f32 - (per_side as f32 - 1.0) / 2.0) * 36.0;
            points.push(point(x, y, (side * per_side + k) as i32, "starting_position"));
        }
    }
    for y in [-45.0, 0.0, 45.0] {
        points.push(point(0.0, y, -1, "victory_point"));
        points.push(point(-25.0, y + 12.0, -1, "strategic_point"));
        points.push(point(25.0, y - 12.0, -1, "strategic_point"));
    }
    let mut cells = vec![0u8; 64 * 64];
    for (i, cell) in cells.iter_mut().enumerate() {
        *cell = u8::from(i % 11 == 0) + u8::from(i % 37 == 0);
    }
    let map = ScenarioMap {
        vfs_base: "rejoin-field".into(),
        info: ScenarioInfo {
            scenario_name: "rejoin field".into(),
            max_players: seats as u32,
            playable_width: 256.0,
            playable_height: 256.0,
            points,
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
        cover: CoverGrid { width: 64, height: 64, cells, objects: Vec::new() },
        placed_entities: Vec::new(),
        terrain_layers: Vec::new(),
        terrain_decals: Vec::new(),
        terrain_splines: Vec::new(),
    };
    Ground { name: "field".into(), map, stats: ArmyStatsDb::defaults(), houses: None }
}

/// The armies of a match, by seat: Allied seats are odd and Axis seats even, as in a fresh
/// lobby. All five armies play in every 3v3 and 4v4, and over a few seeds in every 2v2.
fn armies(size: TeamSize, seed: u64) -> Vec<Faction> {
    let allies = [Faction::Soviet, Faction::UsForces, Faction::British];
    let axis = [Faction::Wehrmacht, Faction::Okw];
    (0..size.seats())
        .map(|i| {
            let at = seed as usize + i / 2;
            if i % 2 == 0 { allies[at % allies.len()] } else { axis[at % axis.len()] }
        })
        .collect()
}

/// The world every client builds when the match starts.
fn start_world(ground: &Ground, lobby: &SessionLobby, seed: u64) -> SimWorld {
    let players = lobby
        .seats
        .iter()
        .map(|seat| (seat.team, Faction::from_code(&seat.faction_code).expect("faction")))
        .collect();
    let setup = MatchSetup { seed, players };
    let mut world = SimWorld::from_map_with_rules(ground.map.clone(), ground.stats.clone(), &setup, &lobby.rules);
    if let Some(vfs) = &ground.houses {
        world.enrich_world_buildings_from_vfs(vfs);
        world.bake_house_nav();
    }
    // A match won early goes on, so that every fault still gets its turn.
    world.continue_after_victory = true;
    world
}

fn apply(world: &mut SimWorld, bundle: &TickBundle) {
    for (seat, cmds) in &bundle.player_commands {
        world.apply_commands(seat - 1, cmds);
    }
    world.step();
}

// ---- what goes wrong -----------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    /// The line breaks. The server hears of it after `notice_ms` (a half-open connection), or
    /// never, if the player is back sooner. With `crash` the client loses its world as well.
    Drop { seat: u8, notice_ms: u64, crash: bool },
    Rejoin { seat: u8 },
    /// F11.
    Copilot { seat: u8, on: bool },
    /// The lobby host switches the tactical pause.
    Pause { paused: bool },
    /// A client's world goes wrong, as a miscompiled or tampered client's would.
    Corrupt { seat: u8 },
}

#[derive(Debug, Clone)]
struct Case {
    seed: u64,
    size: TeamSize,
    label: &'static str,
    /// `(virtual ms after the match starts, what happens)`, in order.
    faults: Vec<(u64, Fault)>,
    grace_ms: u64,
    /// One-way latency range.
    latency_ms: (u64, u64),
    /// Uplink and downlink of a client.
    bytes_per_ms: u64,
    /// The match goes on this long after everybody is back.
    tail_ticks: u64,
}

impl Case {
    fn new(seed: u64, size: TeamSize, label: &'static str) -> Self {
        Self {
            seed,
            size,
            label,
            faults: Vec::new(),
            grace_ms: 2_000,
            latency_ms: (10, 70),
            bytes_per_ms: 12_000,
            tail_ticks: 200,
        }
    }

    fn at(mut self, tick: u64, fault: Fault) -> Self {
        self.faults.push((tick * TICK_MS, fault));
        self
    }

    fn named(size: TeamSize) -> &'static str {
        match size {
            TeamSize::OneVOne => "1v1",
            TeamSize::TwoVTwo => "2v2",
            TeamSize::ThreeVThree => "3v3",
            TeamSize::FourVFour => "4v4",
        }
    }

    /// Drop, grace, AI takeover, return, handback.
    fn handback(seed: u64, size: TeamSize) -> Self {
        let mut rng = Rng::new(seed, 1);
        let seat = rng.within(1, size.seats() as u64 + 1) as u8;
        let out = rng.within(90, 130);
        let back = out + rng.within(60, 100);
        Self::new(seed, size, "handback")
            .at(out, Fault::Drop { seat, notice_ms: rng.within(0, 400), crash: true })
            .at(back, Fault::Rejoin { seat })
    }

    /// Two players gone at the same time come back last out, first in; then two leave in the
    /// very same moment.
    fn overlapping(seed: u64, size: TeamSize) -> Self {
        let mut rng = Rng::new(seed, 2);
        let seats = size.seats() as u64;
        let first = rng.within(1, seats + 1) as u8;
        let second = ((u64::from(first) - 1 + rng.within(1, seats)) % seats) as u8 + 1;
        let drop = |rng: &mut Rng, seat, crash| Fault::Drop { seat, notice_ms: rng.within(0, 300), crash };
        Self::new(seed, size, "overlapping")
            .at(70, drop(&mut rng, first, true))
            .at(70 + rng.within(1, 24), drop(&mut rng, second, false))
            .at(140, Fault::Rejoin { seat: second })
            .at(140 + rng.within(0, 20), Fault::Rejoin { seat: first })
            .at(200, drop(&mut rng, first, false))
            .at(200, drop(&mut rng, second, true))
            .at(200 + rng.within(2, 40), Fault::Rejoin { seat: first })
            .at(240, Fault::Rejoin { seat: second })
    }

    /// Everybody hammers F11 while giving orders; one player drops with the copilot on.
    fn copilot(seed: u64, size: TeamSize) -> Self {
        let mut rng = Rng::new(seed, 3);
        let mut case = Self::new(seed, size, "copilot");
        let mut on = vec![false; size.seats()];
        let mut tick = 40;
        while tick < 260 {
            let seat = rng.within(0, on.len() as u64) as usize;
            on[seat] ^= true;
            case = case.at(tick, Fault::Copilot { seat: seat as u8 + 1, on: on[seat] });
            tick += rng.within(0, 9);
        }
        let seat = rng.within(1, on.len() as u64 + 1) as u8;
        case = case
            .at(130, Fault::Copilot { seat, on: true })
            .at(135, Fault::Drop { seat, notice_ms: 0, crash: false })
            // Inside the grace window half of the time, so the copilot is still on.
            .at(135 + rng.within(4, 40), Fault::Rejoin { seat });
        case.sorted()
    }

    /// Anything, any time: drops of every kind and length, half-open lines, instant returns,
    /// pauses, F11, everybody gone at once, and now and then a client gone wrong.
    fn chaos(seed: u64, size: TeamSize, ticks: u64) -> Self {
        let mut rng = Rng::new(seed, 4);
        let seats = size.seats();
        let mut case = Self::new(seed, size, "chaos");
        case.grace_ms = *rng.pick(&[500, 2_000, 5_000]).unwrap();
        case.latency_ms = *rng.pick(&[(1, 4), (10, 70), (30, 300)]).unwrap();
        case.bytes_per_ms = *rng.pick(&[2_500, 12_000, 125_000]).unwrap();
        let corrupts = rng.one_in(3);
        // When each seat is back on line, and the copilots.
        let mut back = vec![0u64; seats];
        let mut copilot = vec![false; seats];
        let mut paused_until = 0;
        let mut tick = 30;
        while tick < ticks {
            tick += rng.within(1, 26);
            let i = rng.within(0, seats as u64) as usize;
            let seat = i as u8 + 1;
            let leave = |case: &mut Self, rng: &mut Rng, i: usize| {
                let away = match rng.within(0, 4) {
                    0 => rng.within(1, 6),
                    1 => rng.within(6, 40),
                    _ => rng.within(40, 130),
                };
                let fault = Fault::Drop {
                    seat: i as u8 + 1,
                    notice_ms: if rng.one_in(4) { rng.within(500, 4_000) } else { rng.within(0, 200) },
                    crash: rng.one_in(2),
                };
                case.faults.push((tick * TICK_MS, fault));
                case.faults.push(((tick + away) * TICK_MS, Fault::Rejoin { seat: i as u8 + 1 }));
                tick + away + 1
            };
            match rng.within(0, 20) {
                0..=8 if back[i] < tick => back[i] = leave(&mut case, &mut rng, i),
                9 => {
                    for (i, back) in back.iter_mut().enumerate().filter(|(_, back)| **back < tick) {
                        *back = leave(&mut case, &mut rng, i);
                    }
                }
                10..=15 => {
                    copilot[i] ^= true;
                    case = case.at(tick, Fault::Copilot { seat, on: copilot[i] });
                }
                16 if paused_until < tick => {
                    paused_until = tick + rng.within(4, 60);
                    case = case
                        .at(tick, Fault::Pause { paused: true })
                        .at(paused_until, Fault::Pause { paused: false });
                }
                17 if corrupts => case = case.at(tick, Fault::Corrupt { seat }),
                _ => {}
            }
        }
        case.sorted()
    }

    fn sorted(mut self) -> Self {
        self.faults.sort_by_key(|f| f.0);
        self
    }

    /// Whether a client goes wrong on purpose, and desyncs are therefore expected.
    fn corrupts(&self) -> bool {
        self.faults.iter().any(|(_, f)| matches!(f, Fault::Corrupt { .. }))
    }
}

// ---- a client ------------------------------------------------------------------------------

/// A player's game, as the client's session bridge runs it.
struct Client {
    seat: u8,
    name: String,
    token: Option<u64>,
    conn: Option<ConnId>,
    /// The player wants to be in the match (their line may be down all the same).
    online: bool,
    lobby: Option<SessionLobby>,
    start: Option<Arc<SimWorld>>,
    world: Option<SimWorld>,
    last_applied: Option<ResumePoint>,
    /// `(tick, hash)` of every tick stepped since the last look.
    steps: Vec<(u64, u64)>,
    ais: BTreeMap<u8, TacticalAiController>,
    next_ai_tick: u64,
    rng: Rng,
    /// The world went wrong and has not been replaced yet.
    tainted: bool,
    resyncs: Vec<ResyncBase>,
    errors: Vec<String>,
    faults: Vec<String>,
    inbox: Vec<Arc<Vec<u8>>>,
    outbox: Vec<NetMsg>,
}

impl Client {
    fn tick(&self) -> u64 {
        self.world.as_ref().map_or(0, |w| w.tick)
    }

    fn step(&mut self, world: &mut SimWorld, bundle: &TickBundle) {
        if bundle.tick <= world.tick {
            return;
        }
        if bundle.tick != world.tick + 1 {
            self.faults.push(format!("got tick {} while standing at {}", bundle.tick, world.tick));
            return;
        }
        apply(world, bundle);
        let hash = world.state_hash();
        self.steps.push((world.tick, hash));
        let interval = self.lobby.as_ref().map_or(8, |l| l.hash_interval.max(1));
        if world.tick.is_multiple_of(interval) {
            self.last_applied = Some(ResumePoint { tick: world.tick, state_hash: hash });
            self.outbox.push(NetMsg::StateHash { tick: world.tick, hash });
        }
    }

    /// Read what arrived, then think.
    fn pump(&mut self) {
        for bytes in std::mem::take(&mut self.inbox) {
            match serde_json::from_slice(&bytes) {
                Ok(NetMessage::Session(msg)) => self.receive(msg),
                other => self.faults.push(format!("unreadable frame: {other:?}")),
            }
        }
        self.think();
    }

    fn receive(&mut self, msg: NetMsg) {
        match msg {
            NetMsg::Welcome { player_id, reconnect_token, lobby, .. } => {
                if player_id != Some(self.seat) {
                    self.faults.push(format!("welcomed to seat {player_id:?}"));
                }
                self.token = Some(reconnect_token);
                self.lobby = Some(lobby);
            }
            NetMsg::MatchStart { lobby } => {
                self.lobby = Some(lobby);
                self.world = self.start.as_deref().cloned();
            }
            NetMsg::Lobby(lobby) => self.lobby = Some(lobby),
            NetMsg::SeatStatus { player_id, status, ai_takeover } => {
                let seats = self.lobby.iter_mut().flat_map(|l| l.seats.iter_mut());
                for seat in seats.filter(|s| s.player_id == player_id) {
                    (seat.status, seat.ai_takeover) = (status, ai_takeover);
                }
            }
            NetMsg::Tick(bundle) => match self.world.take() {
                Some(mut world) => {
                    self.step(&mut world, &bundle);
                    self.world = Some(world);
                }
                None => self.faults.push(format!("tick {} before any world", bundle.tick)),
            },
            NetMsg::SnapshotRequest { .. } => {
                // A client that is itself waiting for a world has none to give.
                if let Some(world) = &self.world {
                    self.outbox.push(NetMsg::SnapshotOffer {
                        tick: world.tick,
                        state_hash: world.state_hash(),
                        snapshot_bytes: GamePeer::pack_snapshot(&world.snapshot_bytes().expect("snapshot")),
                    });
                }
            }
            NetMsg::ResyncSnapshot { tick, state_hash, snapshot_bytes, catch_up, base, .. } => {
                let world = match base {
                    ResyncBase::Snapshot => GamePeer::unpack_snapshot(&snapshot_bytes)
                        .and_then(|plain| SimWorld::from_snapshot_bytes(&plain).ok()),
                    ResyncBase::KeepWorld => self.world.take(),
                    ResyncBase::FromStart => self.start.as_deref().cloned(),
                };
                let Some(mut world) = world else {
                    self.faults.push(format!("no world for a {base:?} resync at tick {tick}"));
                    self.outbox.push(NetMsg::ResyncAck { tick: 0, state_hash: 0, ok: false });
                    return;
                };
                let ok = base == ResyncBase::FromStart
                    || (base == ResyncBase::KeepWorld && world.tick > tick)
                    || (world.tick, world.state_hash()) == (tick, state_hash);
                if !ok {
                    self.faults.push(format!(
                        "the {base:?} world for tick {tick} hashes to {:016x} at tick {}, announced as {state_hash:016x}",
                        world.state_hash(),
                        world.tick
                    ));
                }
                if base != ResyncBase::KeepWorld {
                    self.tainted = false;
                    self.steps.push((world.tick, world.state_hash()));
                }
                for bundle in &catch_up {
                    self.step(&mut world, bundle);
                }
                self.resyncs.push(base);
                self.outbox.push(NetMsg::ResyncAck { tick: world.tick, state_hash: world.state_hash(), ok });
                self.world = Some(world);
            }
            NetMsg::Error { message } => self.errors.push(message),
            _ => {}
        }
    }

    /// Every fourth tick: the player's own orders, and those of the seats this client drives.
    fn think(&mut self) {
        let (Some(world), Some(lobby)) = (&self.world, &self.lobby) else {
            return;
        };
        if self.conn.is_none() || lobby.phase != SessionPhase::InMatch || world.tick < self.next_ai_tick {
            return;
        }
        self.next_ai_tick = world.tick - world.tick % 4 + 4;
        let mut decide = |pid: u8, level: u8| {
            let ai = self.ais.entry(pid).or_insert_with(|| {
                let (cover, info) = (world.map().cover.clone(), &world.map().info);
                TacticalAiController::new_with_level(pid, level).with_map_cover(
                    cover,
                    info.playable_width,
                    info.playable_height,
                )
            });
            ai.decide(&world.observe(pid))
        };
        let me = self.seat - 1;
        // The copilot plays the army, or a player who knows what they are doing does.
        let mut own = decide(me, 10);
        let copilot = world.is_ai_takeover(me);
        if self.rng.one_in(if copilot { 24 } else { 3 }) {
            let orders = whims(world, me, &mut self.rng);
            if copilot && orders.iter().any(SimCommand::is_manual_gameplay) {
                // A manual order takes the army back, as in the client.
                own = vec![SimCommand::SetAiTakeover { enabled: false }];
            }
            own.extend(orders);
        }
        let mut out = Vec::new();
        if !own.is_empty() {
            out.push(NetMsg::Commands { commands: own });
        }
        if lobby.ai_driver() == Some(self.seat) {
            for seat in &lobby.seats {
                let away = seat.ai_takeover && seat.status != SeatStatus::Connected;
                if seat.player_id == self.seat || !away || !world.is_ai_takeover(seat.player_id - 1) {
                    continue;
                }
                let commands = decide(seat.player_id - 1, 10);
                if !commands.is_empty() {
                    out.push(NetMsg::AiCommands { player_id: seat.player_id, commands });
                }
            }
        }
        self.outbox.extend(out);
    }
}

/// Orders of a player who clicks about.
fn whims(world: &SimWorld, player: u8, rng: &mut Rng) -> Vec<SimCommand> {
    let mine: Vec<SquadId> = world.squads.values().filter(|s| s.owner == player && s.models > 0).map(|s| s.id).collect();
    let theirs: Vec<SquadId> = world.squads.values().filter(|s| s.owner != player && s.models > 0).map(|s| s.id).collect();
    let (hx, hz) = (world.playable_width * 0.45, world.playable_height * 0.45);
    let mut out = Vec::new();
    for _ in 0..rng.within(1, 5) {
        let Some(&squad_id) = rng.pick(&mine) else {
            break;
        };
        let (x, z) = (rng.metres(hx), rng.metres(hz));
        out.push(match rng.within(0, 9) {
            0 | 1 => SimCommand::Move { squad_id, x, z, facing: rng.one_in(2).then_some(x * 0.017) },
            2..=4 => SimCommand::AttackMove { squad_id, x: x * 0.3, z: z * 0.5 },
            5 => SimCommand::Stop { squad_id },
            6 => SimCommand::Retreat { squad_id },
            7 => SimCommand::Produce { role: SquadRole::LineInfantry },
            _ => match rng.pick(&theirs) {
                Some(&target_id) => SimCommand::AttackSquad { squad_id, target_id },
                None => SimCommand::Stop { squad_id },
            },
        });
    }
    out
}

// ---- the network ---------------------------------------------------------------------------

#[derive(Debug)]
enum Packet {
    ToServer { conn: ConnId, msg: Box<NetMsg> },
    ToClient { conn: ConnId, bytes: Arc<Vec<u8>> },
    /// The server closed the connection; everything before this has arrived.
    Closed { conn: ConnId },
    /// The server's side of a broken line gives up.
    Noticed { conn: ConnId },
}

/// One direction of a connection.
#[derive(Debug, Default, Clone, Copy)]
struct Lane {
    /// When the sender's queue is empty again.
    free_at: u64,
    /// When the last packet arrives: nothing overtakes it.
    last: u64,
}

struct Match {
    case: Case,
    core: SessionCore,
    clients: Vec<Client>,
    now: u64,
    next_conn: ConnId,
    packets: BTreeMap<(u64, u64), Packet>,
    sent: u64,
    lanes: BTreeMap<(ConnId, bool), Lane>,
    rng: Rng,
    start: Arc<SimWorld>,
    reference: SimWorld,
    truth: BTreeMap<u64, u64>,
    /// Checkpoints of the reference, for the replay check.
    marks: Vec<SimWorld>,
    paused: bool,
    stats: Stats,
    problems: Vec<String>,
    largest_snapshot: usize,
}

/// What a match went through.
#[derive(Debug, Default, Clone)]
struct Stats {
    ticks: u64,
    hashes: u64,
    drops: u64,
    rejoins: u64,
    takeovers: u64,
    handbacks: u64,
    ai_orders: u64,
    copilot_toggles: u64,
    corrupted: u64,
    healed: u64,
    snapshots: u64,
    replays_from_start: u64,
    kept_worlds: u64,
    slowest_return_ms: u64,
    commands: u64,
}

impl Stats {
    fn add(&mut self, o: &Self) {
        self.ticks += o.ticks;
        self.hashes += o.hashes;
        self.drops += o.drops;
        self.rejoins += o.rejoins;
        self.takeovers += o.takeovers;
        self.handbacks += o.handbacks;
        self.ai_orders += o.ai_orders;
        self.copilot_toggles += o.copilot_toggles;
        self.corrupted += o.corrupted;
        self.healed += o.healed;
        self.snapshots += o.snapshots;
        self.replays_from_start += o.replays_from_start;
        self.kept_worlds += o.kept_worlds;
        self.slowest_return_ms = self.slowest_return_ms.max(o.slowest_return_ms);
        self.commands += o.commands;
    }
}

impl std::fmt::Display for Stats {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} ticks, {} orders, {} hashes equal, {} drops, {} rejoins (snapshot {}, from start {}, own world {}; \
             slowest {} ms), {} takeovers, {} handbacks, {} AI orders, {} F11, {}/{} bad worlds healed",
            self.ticks,
            self.commands,
            self.hashes,
            self.drops,
            self.rejoins,
            self.snapshots,
            self.replays_from_start,
            self.kept_worlds,
            self.slowest_return_ms,
            self.takeovers,
            self.handbacks,
            self.ai_orders,
            self.copilot_toggles,
            self.healed,
            self.corrupted
        )
    }
}

impl Match {
    /// Everybody joins, picks an army and readies up; the match starts at tick 0.
    fn start(case: Case, ground: &Ground) -> Self {
        let cfg = SessionConfig {
            team_size: case.size,
            grace_ms: case.grace_ms,
            tick_hz: 8,
            host_pause_override: true,
            start_countdown_ms: 0,
            ..SessionConfig::default()
        };
        let mut core = SessionCore::new(cfg, PrivateEloStore::in_memory());
        let armies = armies(case.size, case.seed);
        let mut tokens = BTreeMap::new();
        for (i, army) in armies.iter().enumerate() {
            let conn = i as ConnId + 1;
            core.on_connect(conn, 0);
            core.on_message(conn, hello(&format!("P{conn}"), None, None), 0);
            let faction_code = Some(army.code().to_string());
            core.on_message(conn, NetMsg::SetLoadout { faction_code, commanders: None, bulletins: None }, 0);
        }
        for conn in 1..=armies.len() as ConnId {
            core.on_message(conn, NetMsg::SetReady { ready: true }, 0);
        }
        assert_eq!(core.phase(), SessionPhase::InMatch, "everybody is ready");
        let lobby = core.lobby();
        for out in core.drain_outbound() {
            if let Outbound::Send { to, msg: NetMsg::Welcome { reconnect_token, .. } } = out {
                tokens.insert(to[0], reconnect_token);
            }
        }
        core.drain_events();
        let start = Arc::new(start_world(ground, &lobby, case.seed));
        let clients = (1..=armies.len() as u8)
            .map(|seat| Client {
                seat,
                name: format!("P{seat}"),
                token: tokens.get(&ConnId::from(seat)).copied(),
                conn: Some(ConnId::from(seat)),
                online: true,
                lobby: Some(lobby.clone()),
                start: Some(Arc::clone(&start)),
                world: Some((*start).clone()),
                last_applied: None,
                steps: Vec::new(),
                ais: BTreeMap::new(),
                next_ai_tick: 0,
                rng: Rng::new(case.seed, 100 + u64::from(seat)),
                tainted: false,
                resyncs: Vec::new(),
                errors: Vec::new(),
                faults: Vec::new(),
                inbox: Vec::new(),
                outbox: Vec::new(),
            })
            .collect::<Vec<_>>();
        Self {
            next_conn: armies.len() as ConnId + 1,
            rng: Rng::new(case.seed, 99),
            truth: BTreeMap::from([(0, start.state_hash())]),
            reference: (*start).clone(),
            marks: vec![(*start).clone()],
            start,
            case,
            core,
            clients,
            now: 0,
            packets: BTreeMap::new(),
            sent: 0,
            lanes: BTreeMap::new(),
            paused: false,
            stats: Stats::default(),
            problems: Vec::new(),
            largest_snapshot: 0,
        }
    }

    fn post(&mut self, conn: ConnId, up: bool, bytes: usize, packet: Packet) {
        let latency = self.rng.within(self.case.latency_ms.0, self.case.latency_ms.1);
        let lane = self.lanes.entry((conn, up)).or_default();
        lane.free_at = lane.free_at.max(self.now) + bytes as u64 / self.case.bytes_per_ms;
        lane.last = lane.last.max(lane.free_at + latency);
        self.sent += 1;
        self.packets.insert((lane.last, self.sent), packet);
    }

    /// What the server wants sent goes on its way.
    fn flush_server(&mut self) {
        for out in self.core.drain_outbound() {
            match out {
                Outbound::Close(conn) => self.post(conn, false, 0, Packet::Closed { conn }),
                Outbound::Send { to, msg } => {
                    let bytes = Arc::new(serde_json::to_vec(&NetMessage::Session(msg)).expect("encode"));
                    if bytes.len() > MAX_FRAME_BYTES {
                        self.problems.push(format!("the server made a frame of {} bytes", bytes.len()));
                        continue;
                    }
                    for conn in to {
                        self.post(conn, false, bytes.len(), Packet::ToClient { conn, bytes: Arc::clone(&bytes) });
                    }
                }
            }
        }
        for event in self.core.drain_events() {
            match event {
                ServerEvent::AiTakeover { enabled: true, .. } => self.stats.takeovers += 1,
                ServerEvent::AiTakeover { enabled: false, .. } => self.stats.handbacks += 1,
                ServerEvent::DesyncDetected { tick, player_id, expected, got } => {
                    if self.case.corrupts() {
                        self.stats.healed += 1;
                    } else {
                        self.problems.push(format!(
                            "the server saw seat {player_id} desync at tick {tick}: {got:016x}, agreed {expected:016x}"
                        ));
                    }
                }
                _ => {}
            }
        }
    }

    fn send(&mut self, conn: ConnId, msg: NetMsg) {
        let snapshot = matches!(msg, NetMsg::SnapshotOffer { .. });
        let bytes = serde_json::to_vec(&NetMessage::Session(msg)).expect("encode");
        if snapshot {
            self.largest_snapshot = self.largest_snapshot.max(bytes.len());
        }
        if bytes.len() > MAX_FRAME_BYTES {
            // The client's link refuses it as well: the server never hears of it.
            self.problems.push(format!("a client made a frame of {} bytes (snapshot: {snapshot})", bytes.len()));
            return;
        }
        let NetMessage::Session(msg) = serde_json::from_slice(&bytes).expect("a frame the server can read") else {
            unreachable!("a session frame stays one");
        };
        self.post(conn, true, bytes.len(), Packet::ToServer { conn, msg: Box::new(msg) });
    }

    fn connect(&mut self, i: usize) {
        let conn = self.next_conn;
        self.next_conn += 1;
        let client = &mut self.clients[i];
        client.conn = Some(conn);
        client.inbox.clear();
        let msg = hello(&client.name, client.token, client.last_applied);
        // The line is up once the first frame is through.
        self.core.on_connect(conn, self.now);
        self.send(conn, msg);
        self.stats.rejoins += 1;
    }

    fn inject(&mut self, fault: Fault) {
        match fault {
            Fault::Drop { seat, notice_ms, crash } => {
                let client = &mut self.clients[usize::from(seat) - 1];
                client.online = false;
                if crash {
                    // A new process: it has its token and can build the start world, no more.
                    client.world = None;
                    client.last_applied = None;
                    client.ais.clear();
                    client.next_ai_tick = 0;
                    client.tainted = false;
                }
                let Some(conn) = client.conn.take() else {
                    return;
                };
                self.stats.drops += 1;
                self.sent += 1;
                // Nothing the client sent may arrive after the server hears it is gone.
                let at = (self.now + notice_ms).max(self.lanes.get(&(conn, true)).map_or(0, |l| l.last));
                self.packets.insert((at, self.sent), Packet::Noticed { conn });
            }
            Fault::Rejoin { seat } => {
                let i = usize::from(seat) - 1;
                self.clients[i].online = true;
                if self.clients[i].conn.is_none() {
                    self.connect(i);
                }
            }
            Fault::Copilot { seat, on } => {
                if let Some(conn) = self.clients[usize::from(seat) - 1].conn {
                    self.stats.copilot_toggles += 1;
                    self.send(conn, NetMsg::Commands { commands: vec![SimCommand::SetAiTakeover { enabled: on }] });
                }
            }
            Fault::Pause { paused } => self.paused = paused,
            Fault::Corrupt { seat } => {
                // With fewer healthy players than that, the bad world could win the vote.
                let healthy = self.core.lobby().seats.iter().filter(|s| s.status == SeatStatus::Connected).count();
                let tainted = self.clients.iter().filter(|c| c.tainted).count();
                let client = &mut self.clients[usize::from(seat) - 1];
                if healthy < 4 || tainted > 0 || client.conn.is_none() {
                    return;
                }
                if let Some(world) = client.world.as_mut() {
                    world.players[0].resources.manpower += 1.0;
                    client.tainted = true;
                    self.stats.corrupted += 1;
                }
            }
        }
    }

    /// Ask for the pause we want until we have it: whoever may switch it can drop meanwhile.
    fn see_to_the_pause(&mut self) {
        if self.core.lobby().paused == self.paused || !self.now.is_multiple_of(500) {
            return;
        }
        let host = self.core.lobby().lobby_host;
        if let Some(conn) = host.and_then(|seat| self.clients[usize::from(seat) - 1].conn) {
            self.send(conn, NetMsg::TacticalPause { paused: self.paused, by: 0 });
        }
    }

    fn deliver(&mut self) {
        while let Some(entry) = self.packets.first_entry() {
            if entry.key().0 > self.now {
                break;
            }
            match entry.remove() {
                Packet::ToServer { conn, msg } => self.core.on_message(conn, *msg, self.now),
                Packet::Noticed { conn } => self.core.on_disconnect(conn, self.now),
                Packet::ToClient { conn, bytes } => {
                    if let Some(client) = self.clients.iter_mut().find(|c| c.conn == Some(conn)) {
                        client.inbox.push(bytes);
                    }
                }
                Packet::Closed { conn } => {
                    if let Some(client) = self.clients.iter_mut().find(|c| c.conn == Some(conn)) {
                        client.conn = None;
                        let why = client.errors.last().cloned().unwrap_or_default();
                        self.problems.push(format!("the server hung up on seat {}: {why}", client.seat));
                    }
                }
            }
        }
    }

    /// The reference plays the ticks sealed since the last look.
    fn follow_history(&mut self) {
        for bundle in &self.core.history()[self.reference.tick as usize..] {
            apply(&mut self.reference, bundle);
            self.truth.insert(self.reference.tick, self.reference.state_hash());
            self.stats.commands += bundle.player_commands.iter().map(|(_, c)| c.len() as u64).sum::<u64>();
            if self.reference.tick.is_multiple_of(100) {
                self.marks.push(self.reference.clone());
            }
            for (seat, cmds) in &bundle.player_commands {
                let away = self.clients[usize::from(*seat) - 1].conn.is_none();
                if away && self.reference.is_ai_takeover(seat - 1) {
                    self.stats.ai_orders += cmds.len() as u64;
                }
            }
        }
    }

    fn step(&mut self) {
        self.now += STEP_MS;
        self.deliver();
        self.core.update(self.now);
        self.see_to_the_pause();
        self.flush_server();
        self.follow_history();

        // Every client is a machine of its own.
        thread::scope(|scope| {
            for client in self.clients.iter_mut().filter(|c| c.conn.is_some() && !c.inbox.is_empty()) {
                scope.spawn(move || client.pump());
            }
        });
        for i in 0..self.clients.len() {
            let client = &mut self.clients[i];
            let (conn, seat, tainted) = (client.conn, client.seat, client.tainted);
            let outbox = std::mem::take(&mut client.outbox);
            for (tick, hash) in std::mem::take(&mut client.steps) {
                match self.truth.get(&tick) {
                    Some(&truth) if truth == hash => self.stats.hashes += 1,
                    // A bad world, or one that a client with a bad world handed on: the server
                    // has to find it out by itself, and the end of the match checks that it did.
                    Some(_) if tainted || self.case.corrupts() => {}
                    truth => {
                        let last = self.clients[i].resyncs.last();
                        self.problems.push(format!(
                            "seat {seat} at tick {tick}: {hash:016x}, the sealed ticks give {truth:016x?} (last resync: {last:?})"
                        ));
                    }
                }
            }
            if let Some(conn) = conn {
                for msg in outbox {
                    self.send(conn, msg);
                }
            }
        }
    }

    /// Everybody is in the match, at the newest world, and nobody waits for anything.
    fn settled(&self) -> bool {
        let lobby = self.core.lobby();
        let tick = self.core.current_tick();
        !lobby.paused
            && lobby.seats.iter().all(|s| s.status == SeatStatus::Connected && !s.ai_takeover)
            && self.clients.iter().all(|c| c.conn.is_some() && !c.tainted && c.tick() + 16 >= tick)
    }

    fn in_trouble(&self) -> bool {
        !self.problems.is_empty() || self.clients.iter().any(|c| !c.faults.is_empty())
    }

    /// Play the whole case. `Err` says what broke, with the seed that repeats it.
    fn play(mut self) -> Result<Played, String> {
        let faults = std::mem::take(&mut self.case.faults);
        let mut away_since: BTreeMap<u8, u64> = BTreeMap::new();
        let mut next = 0;
        while next < faults.len() && !self.in_trouble() {
            while let Some((at, fault)) = faults.get(next).filter(|f| f.0 <= self.now) {
                let _ = at;
                self.case.faults.push(faults[next]);
                self.inject(*fault);
                next += 1;
            }
            self.step();
            self.time_returns(&mut away_since);
        }
        self.case.faults.clone_from(&faults);
        self.paused = false;
        let deadline = self.now + SETTLE_MS;
        while !self.settled() && !self.in_trouble() {
            self.step();
            self.time_returns(&mut away_since);
            if self.now > deadline {
                self.problems.push("not everybody got back in step in a minute".into());
            }
        }
        // Everybody takes their army back and plays on.
        for i in 0..self.clients.len() {
            if let Some(conn) = self.clients[i].conn {
                self.send(conn, NetMsg::Commands { commands: vec![SimCommand::SetAiTakeover { enabled: false }] });
            }
        }
        let from = self.core.current_tick();
        while self.core.current_tick() < from + self.case.tail_ticks && !self.in_trouble() {
            self.step();
        }
        if !self.in_trouble() {
            self.check_the_end(from);
        }
        if self.in_trouble() {
            return Err(self.report());
        }
        for client in &self.clients {
            for base in &client.resyncs {
                match base {
                    ResyncBase::Snapshot => self.stats.snapshots += 1,
                    ResyncBase::FromStart => self.stats.replays_from_start += 1,
                    ResyncBase::KeepWorld => self.stats.kept_worlds += 1,
                }
            }
        }
        self.stats.ticks = self.core.current_tick();
        Ok(Played {
            stats: self.stats,
            history: self.core.history().to_vec(),
            start: self.start,
            truth: self.truth,
            largest_snapshot: self.largest_snapshot,
        })
    }

    fn time_returns(&mut self, away_since: &mut BTreeMap<u8, u64>) {
        for seat in &self.core.lobby().seats {
            let back = self.clients[usize::from(seat.player_id) - 1].conn.is_some();
            if seat.status == SeatStatus::Connected || !back {
                if let Some(since) = away_since.remove(&seat.player_id).filter(|_| back) {
                    self.stats.slowest_return_ms = self.stats.slowest_return_ms.max(self.now - since);
                }
            } else if !self.paused {
                away_since.entry(seat.player_id).or_insert(self.now);
            }
        }
    }

    fn check_the_end(&mut self, from: u64) {
        let mut problems = Vec::new();
        for client in &self.clients {
            let world = client.world.as_ref().expect("a world");
            if self.truth.get(&world.tick) != Some(&world.state_hash()) {
                problems.push(format!("seat {} ends at tick {} in another world", client.seat, world.tick));
            }
            // Orders of whoever was away must count again.
            let heard = self.core.history()[from as usize..]
                .iter()
                .any(|b| b.player_commands.iter().any(|(seat, _)| *seat == client.seat));
            if !heard {
                problems.push(format!("no order of seat {} was sealed after the last fault", client.seat));
            }
            // Orders for a seat whose player is just back, or from a client that has just handed the
            // driving over, cross the news on the way; the server refuses them, and that is all.
            let odd = client.errors.iter().find(|e| {
                !e.contains("not under AI takeover") && !e.contains("only the AI driver") && !e.contains("lobby host")
            });
            if let Some(message) = odd {
                problems.push(format!("the server told seat {}: {message}", client.seat));
            }
        }
        if !self.reference.ai_takeover_players().is_empty() {
            problems.push(format!("the AI kept the armies of players {:?}", self.reference.ai_takeover_players()));
        }
        let agreed = (from..=self.core.current_tick()).filter(|t| self.core.verified_hash(*t).is_some()).count();
        if agreed == 0 {
            problems.push("the server settled no hash round after the last fault".into());
        }
        for tick in 0..=self.core.current_tick() {
            if let Some(hash) = self.core.verified_hash(tick).filter(|h| self.truth.get(&tick) != Some(h)) {
                problems.push(format!("the server agreed on {hash:016x} for tick {tick}, against its own ticks"));
            }
        }
        // The sealed ticks are the match: from any point of it, saved and loaded, to the end.
        let ticks = self.core.history();
        let end = self.reference.state_hash();
        let outcomes: Vec<Option<String>> = thread::scope(|scope| {
            let runs: Vec<_> = self
                .marks
                .iter()
                .map(|mark| {
                    scope.spawn(move || {
                        let bytes = mark.snapshot_bytes().expect("snapshot");
                        let mut world = SimWorld::from_snapshot_bytes(&bytes).expect("restore");
                        for bundle in &ticks[mark.tick as usize..] {
                            apply(&mut world, bundle);
                        }
                        (world.state_hash() != end).then(|| {
                            format!("replayed from tick {} the match ends in another world", mark.tick)
                        })
                    })
                })
                .collect();
            runs.into_iter().map(|run| run.join().expect("replay")).collect()
        });
        problems.extend(outcomes.into_iter().flatten());
        self.problems.extend(problems);
    }

    fn report(&self) -> String {
        let mut out = format!(
            "{} {} seed {} broke at tick {} ({} ms, grace {} ms, latency {:?} ms, {} bytes/ms)",
            Case::named(self.case.size),
            self.case.label,
            self.case.seed,
            self.core.current_tick(),
            self.now,
            self.case.grace_ms,
            self.case.latency_ms,
            self.case.bytes_per_ms,
        );
        for problem in self.problems.iter().take(8) {
            let _ = write!(out, "\n  {problem}");
        }
        for client in &self.clients {
            for fault in client.faults.iter().take(4) {
                let _ = write!(out, "\n  seat {}: {fault}", client.seat);
            }
        }
        for seat in &self.core.lobby().seats {
            let client = &self.clients[usize::from(seat.player_id) - 1];
            let _ = write!(
                out,
                "\n  seat {} {}: {:?}, AI {}, line {:?}, at tick {}, resyncs {:?}, told {:?}",
                seat.player_id,
                seat.faction_code,
                seat.status,
                seat.ai_takeover,
                client.conn,
                client.tick(),
                client.resyncs,
                client.errors.last()
            );
        }
        let past = self.case.faults.iter().filter(|f| f.0 <= self.now).rev().take(12).collect::<Vec<_>>();
        for (at, fault) in past.into_iter().rev() {
            let _ = write!(out, "\n  tick {:>5}: {fault:?}", at / TICK_MS);
        }
        out
    }
}

/// A match that went well.
struct Played {
    stats: Stats,
    history: Vec<TickBundle>,
    start: Arc<SimWorld>,
    truth: BTreeMap<u64, u64>,
    largest_snapshot: usize,
}

fn hello(name: &str, token: Option<u64>, resume: Option<ResumePoint>) -> NetMsg {
    NetMsg::Hello {
        name: name.into(),
        reconnect_token: token,
        failover_addr: None,
        resume,
        spectator: false,
        client_version: poz2_version::wire_version(),
        stats_hash: String::new(),
        pubkey_hex: None,
        room_id: None,
    }
}

fn play(case: Case, ground: &Ground) -> Result<Played, String> {
    Match::start(case, ground).play()
}

fn must(case: Case) -> Stats {
    let ground = field(case.size.seats());
    let (label, size) = (case.label, case.size);
    match play(case, &ground) {
        Ok(played) => {
            println!("{} {label}: {}", Case::named(size), played.stats);
            played.stats
        }
        Err(why) => panic!("{why}"),
    }
}

// ---- the quick suite -----------------------------------------------------------------------

#[test]
fn a_dropped_player_gets_the_army_back_from_the_ai_in_step_with_everybody() {
    for (seed, size) in [(1, TeamSize::TwoVTwo), (2, TeamSize::FourVFour)] {
        let stats = must(Case::handback(seed, size));
        assert_eq!((stats.takeovers, stats.handbacks), (1, 1));
        assert!(stats.ai_orders > 0, "the AI played the army meanwhile");
        assert_eq!(stats.snapshots, 1, "the player came back on another player's world");
    }
}

#[test]
fn two_players_gone_at_once_come_back_in_reverse_order() {
    // The sweep plays the same in 4v4.
    let stats = must(Case::overlapping(3, TeamSize::ThreeVThree));
    assert_eq!((stats.drops, stats.rejoins), (4, 4));
    assert!(stats.takeovers >= 3 && stats.handbacks == stats.takeovers, "{stats}");
}

#[test]
fn hammering_the_copilot_key_in_combat_never_breaks_step() {
    for (seed, size) in [(5, TeamSize::TwoVTwo), (6, TeamSize::ThreeVThree)] {
        let stats = must(Case::copilot(seed, size));
        assert!(stats.copilot_toggles > 40, "{stats}");
    }
}

#[test]
fn chaos_always_settles_into_one_world() {
    let mut total = Stats::default();
    for (seed, size) in [(7, TeamSize::TwoVTwo), (8, TeamSize::ThreeVThree), (9, TeamSize::FourVFour)] {
        total.add(&must(Case::chaos(seed, size, 150)));
    }
    assert!(total.rejoins >= 10, "{total}");
}

/// The fuzzer has teeth: a client gone wrong is noticed, by the server and by the reference.
#[test]
fn a_world_gone_wrong_is_found_and_healed() {
    let stats = must(Case::new(10, TeamSize::TwoVTwo, "corrupt").at(60, Fault::Corrupt { seat: 3 }));
    assert_eq!(stats.corrupted, 1);
    assert!(stats.healed >= 1 && stats.snapshots >= 1, "{stats}");
}

#[test]
fn a_seed_always_plays_the_same_match() {
    let run = || {
        let case = Case::chaos(11, TeamSize::TwoVTwo, 80);
        let played = play(case, &field(4)).unwrap_or_else(|why| panic!("{why}"));
        (played.history, played.truth)
    };
    let (first, second) = (run(), run());
    assert!(first == second, "the same seed sealed other ticks");
}

/// On a slow line a large world takes longer than the server waits for it. It used to be thrown
/// away when it came, and the returning player waited for one provider after the other.
#[test]
fn a_world_that_comes_late_still_serves() {
    let mut core = SessionCore::new(SessionConfig { tick_hz: 0, start_countdown_ms: 0, ..SessionConfig::default() }, PrivateEloStore::in_memory());
    for conn in 1..=4 {
        core.on_connect(conn, 0);
        core.on_message(conn, hello(&format!("P{conn}"), None, None), 0);
    }
    for conn in 1..=4 {
        core.on_message(conn, NetMsg::SetReady { ready: true }, 0);
    }
    let sent = |core: &mut SessionCore| -> Vec<(ConnId, NetMsg)> {
        let sends = core.drain_outbound().into_iter().filter_map(|out| match out {
            Outbound::Send { to, msg } => Some((to, msg)),
            Outbound::Close(_) => None,
        });
        sends.flat_map(|(to, msg)| to.into_iter().map(move |conn| (conn, msg.clone()))).collect()
    };
    let token = sent(&mut core).into_iter().find_map(|(to, msg)| match msg {
        NetMsg::Welcome { reconnect_token, .. } if to == 4 => Some(reconnect_token),
        _ => None,
    });
    for _ in 0..8 {
        core.seal_tick();
    }
    core.on_disconnect(4, 100);
    core.on_connect(5, 200);
    core.on_message(5, hello("P4", token, None), 200);
    let asked = |sent: Vec<(ConnId, NetMsg)>| {
        sent.into_iter().find(|(_, msg)| matches!(msg, NetMsg::SnapshotRequest { .. })).map(|(to, _)| to)
    };
    let first = asked(sent(&mut core)).expect("somebody is asked for a world");
    core.update(200 + SessionConfig::default().snapshot_timeout_ms);
    let second = asked(sent(&mut core)).expect("the next one is asked");
    assert_ne!(first, second);
    core.on_message(first, NetMsg::SnapshotOffer { tick: 8, state_hash: 7, snapshot_bytes: vec![1, 2, 3] }, 6_000);
    let got = sent(&mut core).into_iter().find_map(|(to, msg)| match msg {
        NetMsg::ResyncSnapshot { tick, snapshot_bytes, base, .. } if to == 5 => Some((tick, snapshot_bytes, base)),
        _ => None,
    });
    assert_eq!(got, Some((8, vec![1, 2, 3], ResyncBase::Snapshot)));
}

// ---- the client's side of the line ---------------------------------------------------------

/// A world that is only the digest of its ticks, padded to the size of a large map.
#[derive(Clone, Default)]
struct Digest {
    tick: u64,
    hash: u64,
}

impl Digest {
    fn apply(&mut self, bundle: &TickBundle) {
        // As the game does: what the world already holds is not played again.
        if bundle.tick <= self.tick {
            return;
        }
        assert_eq!(bundle.tick, self.tick + 1, "every tick in order");
        let text = serde_json::to_string(bundle).unwrap();
        self.hash = text.bytes().fold(self.hash ^ bundle.tick, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
        self.tick = bundle.tick;
    }

    fn save(&self, pad: usize) -> Vec<u8> {
        let mut out = [self.tick.to_le_bytes(), self.hash.to_le_bytes()].concat();
        // About as repetitive as a map: heights that barely change, rows that repeat.
        let cells = (0..pad / 4).flat_map(|i| (100.0 + (i / 16 % 512) as f32 * 0.25).to_le_bytes());
        out.extend(cells);
        out
    }

    fn load(bytes: &[u8]) -> Self {
        let word = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
        Self { tick: word(0), hash: word(8) }
    }
}

/// A client on a real socket that reports its hash as the game does, every `hash_interval`.
struct Player {
    peer: GamePeer,
    world: Digest,
    pad: usize,
    started: bool,
    resyncs: Vec<(ResyncBase, usize)>,
    desyncs: usize,
    promote_with: Option<Digest>,
}

impl Player {
    fn join(addr: &str, cfg: PeerConfig, pad: usize) -> Self {
        let peer = GamePeer::connect(addr, cfg).expect("connect");
        let world = Digest::default();
        Self { peer, world, pad, started: false, resyncs: Vec::new(), desyncs: 0, promote_with: None }
    }

    fn apply(&mut self, bundle: &TickBundle) {
        let before = self.world.tick;
        self.world.apply(bundle);
        if self.world.tick > before && self.world.tick.is_multiple_of(8) {
            self.peer.report_hash(self.world.tick, self.world.hash);
        }
    }

    fn pump(&mut self) {
        for event in self.peer.poll() {
            match event {
                PeerEvent::Net(NetMsg::MatchStart { .. }) => self.started = true,
                PeerEvent::Net(NetMsg::Tick(bundle)) => self.apply(&bundle),
                PeerEvent::Net(NetMsg::DesyncDetected { .. }) => self.desyncs += 1,
                PeerEvent::Net(NetMsg::SnapshotRequest { .. }) => {
                    self.peer.provide_snapshot(self.world.tick, self.world.hash, self.world.save(self.pad));
                }
                PeerEvent::Net(NetMsg::ResyncSnapshot { tick, state_hash, snapshot_bytes, catch_up, base, .. }) => {
                    match base {
                        ResyncBase::Snapshot => self.world = Digest::load(&snapshot_bytes),
                        ResyncBase::FromStart => self.world = Digest::default(),
                        ResyncBase::KeepWorld => {}
                    }
                    let ok = base == ResyncBase::FromStart
                        || (base == ResyncBase::KeepWorld && self.world.tick > tick)
                        || (self.world.tick, self.world.hash) == (tick, state_hash);
                    self.resyncs.push((base, snapshot_bytes.len()));
                    catch_up.iter().for_each(|bundle| self.world.apply(bundle));
                    self.peer.ack_resync(self.world.tick, self.world.hash, ok);
                }
                PeerEvent::PromoteRequired { .. } => {
                    let world = self.promote_with.take().unwrap_or_else(|| self.world.clone());
                    self.world = world.clone();
                    self.peer.promote_to_host(world.tick, world.hash, world.save(self.pad)).expect("promote");
                }
                _ => {}
            }
        }
    }
}

fn pump_until(players: &mut [Player], what: &str, mut done: impl FnMut(&[Player]) -> bool) {
    let began = Instant::now();
    loop {
        players.iter_mut().for_each(Player::pump);
        if done(players) {
            return;
        }
        assert!(began.elapsed() < Duration::from_secs(30), "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(1));
    }
}

/// `count` players in a running 2v2 whose ticks are sealed by hand.
fn by_hand(count: usize, pad: usize) -> (GameServer, Vec<Player>) {
    let cfg = SessionConfig { tick_hz: 0, start_countdown_ms: 0, ..SessionConfig::default() };
    let server = GameServer::bind("127.0.0.1:0", cfg, PrivateEloStore::in_memory()).unwrap();
    let addr = server.local_addr().to_string();
    let mut players = Vec::new();
    for i in 0..count {
        let cfg = PeerConfig {
            name: format!("P{}", i + 1),
            failover_listen: Some("127.0.0.1:0".into()),
            ..PeerConfig::default()
        };
        players.push(Player::join(&addr, cfg, pad));
        pump_until(&mut players, "a seat", |p| p[i].peer.player_id() == Some(i as u8 + 1));
    }
    players[0].peer.send(NetMsg::ForceStart).unwrap();
    pump_until(&mut players, "the start", |p| p.iter().all(|p| p.started && p.peer.roster().len() == count));
    (server, players)
}

/// The world of a large 4v4 map is bigger than a frame: a player who came back never got it,
/// and waited for one provider after the other to time out.
#[test]
fn a_world_larger_than_a_frame_still_reaches_a_returning_player() {
    let pad = 18 * 1024 * 1024;
    let (server, mut players) = by_hand(2, pad);
    for _ in 0..20 {
        server.seal_tick();
    }
    pump_until(&mut players, "tick 20", |p| p.iter().all(|p| p.world.tick == 20));
    let token = players.pop().unwrap().peer.reconnect_token();
    pump_until(&mut players, "the drop", |p| {
        p[0].peer.lobby().is_some_and(|l| l.seat(2).is_some_and(|s| s.status == SeatStatus::Disconnected))
    });
    let cfg = PeerConfig { name: "P2".into(), reconnect_token: token, ..PeerConfig::default() };
    players.push(Player::join(&server.local_addr().to_string(), cfg, pad));
    pump_until(&mut players, "a world", |p| !p[1].resyncs.is_empty());
    assert_eq!(players[1].resyncs, [(ResyncBase::Snapshot, pad + 16)]);
    assert_eq!((players[1].world.tick, players[1].world.hash), (20, players[0].world.hash));
}

/// The old host's last ticks reached one player and not the player who takes over: that world
/// is ahead of the new host's, on ticks that never happened there.
#[test]
fn a_player_ahead_of_the_failover_host_takes_the_new_hosts_world_and_ticks() {
    // At tick 16 every hash is reported, so a resume point at 16 looks as if it were current.
    for last in [16, 18] {
        let (server, mut players) = by_hand(3, 64);
        for _ in 0..last {
            server.seal_tick();
        }
        pump_until(&mut players, "the common ticks", |p| p.iter().all(|p| p.world.tick == last));
        players[0].promote_with = Some(players[0].world.clone());
        // Two more ticks, with orders in them, that the next host is taken not to have seen.
        for k in 0..2 {
            players[2].peer.send_commands(vec![SimCommand::Stop { squad_id: 70 + k }]).unwrap();
            thread::sleep(Duration::from_millis(100));
            server.seal_tick();
        }
        pump_until(&mut players, "the last ticks", |p| p.iter().all(|p| p.world.tick == last + 2));
        drop(server);
        let in_step = |p: &Player| {
            let seat = p.peer.player_id().unwrap();
            let status = |l: &SessionLobby| l.seat(seat).map(|s| s.status);
            !p.peer.is_failing_over() && p.peer.lobby().and_then(status) == Some(SeatStatus::Connected)
        };
        pump_until(&mut players, "the new host", |p| p[0].peer.hosted().is_some() && p.iter().all(in_step));
        for _ in 0..24 {
            players[0].peer.hosted().unwrap().seal_tick();
        }
        let end = last + 24;
        pump_until(&mut players, "the new host's ticks", |p| p.iter().all(|p| p.world.tick == end));
        thread::sleep(Duration::from_millis(100));
        pump_until(&mut players, "the last word", |_| true);
        let ticks = players[0].peer.hosted().unwrap().history();
        for player in &players {
            let seat = player.peer.player_id();
            assert_eq!(player.desyncs, 0, "seat {seat:?} after {last} ticks");
            assert_eq!(player.world.hash, players[0].world.hash, "seat {seat:?} after {last} ticks");
            assert!(player.peer.history() == ticks, "seat {seat:?} could host next with ticks that never were");
        }
    }
}

// ---- the sweep -----------------------------------------------------------------------------

/// The ranked map a seed is played on, or the field without the game's files.
fn ranked_ground(vfs: Option<&Arc<poz2_vfs::Vfs>>, stats: &ArmyStatsDb, size: TeamSize, seed: u64) -> Ground {
    let Some(vfs) = vfs else {
        return field(size.seats());
    };
    let pool = ranked_map_pool(size);
    for k in 0..pool.len() {
        let name = &pool[(seed as usize + k) % pool.len()];
        let Ok(map) = ScenarioMap::load_from_vfs(vfs, &format!("/{name}.sgb")) else {
            continue;
        };
        return Ground { name: name.clone(), map, stats: stats.clone(), houses: Some(Arc::clone(vfs)) };
    }
    field(size.seats())
}

fn env_list(name: &str) -> Vec<String> {
    let value = std::env::var(name).unwrap_or_default();
    value.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect()
}

fn env_number(name: &str, default: u64) -> u64 {
    match std::env::var(name) {
        Ok(value) if !value.is_empty() => value.parse().unwrap_or_else(|_| panic!("{name}={value} is no number")),
        _ => default,
    }
}

/// The match as `poz2 fuzz-rejoin` reads it, to run it through a `.pz2rec`: the setup, every
/// sealed order `(tick, player, order)`, and the hash at the start of every tick.
fn write_match(dir: &str, case: &Case, ground: &Ground, played: &Played) {
    let commands: Vec<(u64, u8, &SimCommand)> = played
        .history
        .iter()
        .flat_map(|b| b.player_commands.iter().flat_map(move |(seat, cmds)| cmds.iter().map(move |c| (b.tick - 1, seat - 1, c))))
        .collect();
    let players: Vec<(u8, Faction)> = played.start.players.iter().map(|p| (p.team, p.faction)).collect();
    let file = serde_json::json!({
        "mode": Case::named(case.size),
        "seed": case.seed,
        "map": ground.houses.is_some().then_some(&ground.name),
        "players": players,
        "rules": played.start.rules,
        "ticks": played.stats.ticks,
        "commands": commands,
        "hashes": played.truth.values().collect::<Vec<_>>(),
    });
    let path = std::path::Path::new(dir).join(format!("{}-{:06}.json", Case::named(case.size), case.seed));
    std::fs::write(&path, serde_json::to_vec(&file).expect("encode")).expect("write the match");
}

/// Many seeds on the ranked maps. Run by `poz2 fuzz-rejoin`; by hand:
/// `POZ2_FUZZ_SEEDS=5 cargo test --release -p poz2-net --test rejoin_fuzzer -- --ignored --nocapture sweep`.
#[test]
#[ignore = "minutes long: run it with `poz2 fuzz-rejoin`"]
fn sweep() {
    let seeds = env_number("POZ2_FUZZ_SEEDS", 5);
    let first = env_number("POZ2_FUZZ_FIRST_SEED", 1);
    let ticks = env_number("POZ2_FUZZ_TICKS", 900);
    let mut modes = env_list("POZ2_FUZZ_MODES");
    if modes.is_empty() {
        modes = ["2v2", "3v3", "4v4"].map(String::from).to_vec();
    }
    let modes: Vec<TeamSize> =
        modes.iter().map(|m| TeamSize::parse(m).unwrap_or_else(|| panic!("{m} is no mode"))).collect();
    let only_field = env_number("POZ2_FUZZ_FIELD", 0) != 0;
    let dir = std::env::var("POZ2_FUZZ_MATCHES").ok().filter(|d| !d.is_empty());
    let vfs = (!only_field)
        .then(|| poz2_vfs::discover_coh2_install(None).ok())
        .flatten()
        .and_then(|install| poz2_vfs::Vfs::mount(&install, "english").ok())
        .map(Arc::new);
    if vfs.is_none() {
        println!("no Company of Heroes 2 install in use: every match is on the open field");
    }
    let stats = vfs.as_ref().map_or_else(ArmyStatsDb::defaults, |v| ArmyStatsDb::load_from_vfs(v));
    let (mut total, mut broken, mut played_on) = (Stats::default(), Vec::new(), BTreeSet::new());
    let mut armies_seen = BTreeSet::new();
    let mut matches = 0;
    for seed in first..first + seeds {
        for &size in &modes {
            let ground = ranked_ground(vfs.as_ref(), &stats, size, seed);
            let case = match seed % 5 {
                0 => Case::overlapping(seed, size),
                1 => Case::copilot(seed, size),
                _ => Case::chaos(seed, size, ticks),
            };
            let (label, began) = (case.label, Instant::now());
            armies_seen.extend(armies(size, seed).iter().map(|f| f.code()));
            matches += 1;
            match play(case.clone(), &ground) {
                Ok(played) => {
                    println!(
                        "ok     {} seed {seed} {label} on {} ({:.1} s, snapshot {} KiB): {}",
                        Case::named(size),
                        ground.name,
                        began.elapsed().as_secs_f32(),
                        played.largest_snapshot / 1024,
                        played.stats
                    );
                    total.add(&played.stats);
                    if let Some(dir) = &dir {
                        write_match(dir, &case, &ground, &played);
                    }
                }
                Err(why) => {
                    println!("BROKEN on {}: {why}", ground.name);
                    broken.push(format!("{} seed {seed}", Case::named(size)));
                }
            }
            played_on.insert(ground.name);
        }
    }
    println!(
        "sweep: {matches} matches, {} broken, {} maps, {} armies: {total}",
        broken.len(),
        played_on.len(),
        armies_seen.len()
    );
    assert!(broken.is_empty(), "broken: {}", broken.join(", "));
}
