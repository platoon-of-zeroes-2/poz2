//! Milestone 72 loopback tests: the real simulation on both ends of real TCP sockets on
//! 127.0.0.1. A LAN host with a joining client, a dedicated server with two clients, a drop
//! and return in the middle of either kind of match, and the build check.
//!
//! The map is a flat field made up here, so nothing of the game's own files is needed.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::thread;
use std::time::{Duration, Instant};

use poz2_map::{CoverGrid, Heightfield, MapPoint, ScenarioInfo, ScenarioMap};
use poz2_net::{
    GamePeer, GameServer, HostEvent, LobbySlot, MatchLobbyConfig, NetClient, NetHost, NetMsg,
    PeerConfig, PeerEvent, PrivateEloStore, ResumePoint, ResyncBase, SeatStatus, ServerMsg,
    SessionConfig, SessionLobby, SessionPhase, SlotController, TeamSize, TickBundle,
};
use poz2_sim::{ArmyStatsDb, Faction, MatchSetup, SimCommand, SimWorld, SquadId, SquadRole};

const LONG: Duration = Duration::from_secs(60);
const OLD_BUILD: &str = "0.64.0+0ddba11";

fn wait<T>(what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(value) = ready() {
            return value;
        }
        assert!(start.elapsed() < LONG, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(1));
    }
}

/// A flat field with the two teams' starts 70 m apart, so the armies meet soon.
fn field(starts: usize) -> ScenarioMap {
    let points = (0..starts)
        .map(|i| MapPoint {
            x: if i % 2 == 0 { -35.0 } else { 35.0 },
            y: (i / 2) as f32 * 40.0,
            owner_id: i as i32,
            ebp_name: "starting_position".into(),
        })
        .collect();
    ScenarioMap {
        vfs_base: "m72".into(),
        info: ScenarioInfo {
            scenario_name: "m72".into(),
            max_players: starts as u32,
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
        cover: CoverGrid { width: 8, height: 8, cells: vec![0u8; 64], objects: Vec::new() },
        placed_entities: Vec::new(),
        terrain_layers: Vec::new(),
        terrain_decals: Vec::new(),
        terrain_splines: Vec::new(),
    }
}

fn build_world(seed: u64, players: Vec<(u8, Faction)>, rules: &poz2_sim::MatchRules) -> SimWorld {
    let map = field(players.len());
    SimWorld::from_map_with_rules(map, ArmyStatsDb::defaults(), &MatchSetup { seed, players }, rules)
}

fn loadout(faction: Faction) -> SimCommand {
    let commander = poz2_sim::RETAIL_COMMANDERS.iter().find(|c| c.faction == faction).expect("commander");
    let bulletin = faction.equippable_bulletins().into_iter().next().expect("bulletin");
    SimCommand::SetRetailLoadout {
        commanders: [Some(commander.server_id), None, None],
        bulletins: [Some(bulletin.server_id), None, None],
    }
}

fn squads_of(world: &SimWorld, player: u8) -> Vec<SquadId> {
    world.squads.values().filter(|s| s.owner == player && s.models > 0).map(|s| s.id).collect()
}

/// What `player` orders at `tick`: a training order, a move, then everyone into the enemy.
fn orders(world: &SimWorld, player: u8, tick: u64) -> Vec<SimCommand> {
    let squads = squads_of(world, player);
    let side = if world.players[player as usize].team == 0 { -1.0 } else { 1.0 };
    match tick {
        2 => vec![SimCommand::Produce { role: SquadRole::Pioneer }],
        4 => squads
            .iter()
            .map(|&squad_id| SimCommand::Move { squad_id, x: side * 20.25, z: 3.1 + f32::from(player), facing: None })
            .collect(),
        t if t >= 40 && t % 40 == 0 => squads
            .iter()
            .map(|&squad_id| SimCommand::AttackMove { squad_id, x: -side * 35.0, z: 0.7 })
            .collect(),
        _ => Vec::new(),
    }
}

fn damage(world: &SimWorld) -> f32 {
    world.match_stats.players.iter().map(|p| p.damage_dealt).sum()
}

// ---- LAN -------------------------------------------------------------------------------

fn slot(player_id: u8, team: u8, faction: &str, controller: SlotController) -> LobbySlot {
    LobbySlot {
        player_id,
        team,
        faction_code: faction.to_string(),
        controller,
        ready: false,
        ai_level: poz2_net::default_ai_level(),
        client_version: String::new(),
        ai_persona: String::new(),
        commanders: Vec::new(),
        bulletins: Vec::new(),
    }
}

/// The host in seat 1, two open seats, a CPU in seat 4. Whoever joins gets seat 2, and seat 3
/// stays empty unless somebody takes it.
fn lan_lobby() -> MatchLobbyConfig {
    MatchLobbyConfig {
        match_id: 72,
        map_path: "data/maps/m72".to_string(),
        seed: 72,
        slots: vec![
            slot(1, 0, "soviet", SlotController::Human { name: "Host".into(), connected: true }),
            slot(2, 0, "aef", SlotController::Empty),
            slot(3, 1, "german", SlotController::Empty),
            slot(4, 1, "west_german", SlotController::TacticalAi),
        ],
        started: false,
        rules: poz2_sim::MatchRules::default(),
        host_release: None, active_mods: Vec::new(), mod_set_hash: String::new(), stats_hash: String::new(),
        start_picks: Vec::new(), map_sides_randomized: false, swap_map_sides: false, launch_countdown_ms: None, tuning_mods: Default::default(),
    }
}

/// The world a peer builds from the lobby it was sent.
fn lan_world(lobby: &MatchLobbyConfig) -> SimWorld {
    let players = lobby
        .slots
        .iter()
        .filter(|s| s.controller != SlotController::Empty)
        .map(|s| (s.team, Faction::from_code(&s.faction_code).expect("faction")))
        .collect();
    build_world(lobby.seed, players, &lobby.rules)
}

fn lan_apply(world: &mut SimWorld, bundle: &TickBundle) {
    assert_eq!(bundle.tick, world.tick, "every tick once and in order");
    if let Some(hash) = bundle.host_state_hash {
        assert_eq!(hash, world.state_hash(), "desync at tick {}", world.tick);
    }
    for (player, cmds) in &bundle.player_commands {
        world.apply_commands(*player, cmds);
    }
    world.step();
}

/// A LAN client as the game runs it.
struct Joiner {
    net: NetClient,
    seat: u8,
    token: String,
    world: Option<SimWorld>,
    errors: Vec<String>,
}

impl Joiner {
    fn join(addr: &str, name: &str, token: Option<String>) -> Self {
        let net = NetClient::connect(addr, name, token).expect("connect");
        let mut joiner = Self { net, seat: 0, token: String::new(), world: None, errors: Vec::new() };
        wait("a seat", || {
            joiner.pump();
            (joiner.seat != 0).then_some(())
        });
        joiner
    }

    fn pump(&mut self) {
        for msg in self.net.poll_messages() {
            match msg {
                ServerMsg::Welcome { assigned_player_id, rejoin_token, .. } => {
                    (self.seat, self.token) = (assigned_player_id, rejoin_token);
                }
                ServerMsg::MatchStarted { lobby } => self.world = Some(lan_world(&lobby)),
                ServerMsg::RejoinCatchup { assigned_player_id, rejoin_token, lobby, history, .. } => {
                    (self.seat, self.token) = (assigned_player_id, rejoin_token);
                    let mut world = lan_world(&lobby);
                    for bundle in &history {
                        lan_apply(&mut world, bundle);
                    }
                    self.world = Some(world);
                }
                ServerMsg::TickAdvance(bundle) => lan_apply(self.world.as_mut().expect("a world to step"), &bundle),
                ServerMsg::Error { message } => self.errors.push(message),
                _ => {}
            }
        }
    }

    fn catch_up_to(&mut self, tick: u64) {
        wait("the client to reach the host's tick", || {
            self.pump();
            (self.world.as_ref().is_some_and(|w| w.tick >= tick)).then_some(())
        });
    }

    fn send(&self, cmds: Vec<SimCommand>) {
        self.net.send_commands(self.seat, cmds).expect("send");
    }
}

struct Lan {
    host: NetHost,
    world: SimWorld,
    /// Every order sealed, by sim player.
    sealed: BTreeMap<u8, Vec<SimCommand>>,
}

impl Lan {
    /// Seal and run one tick; with `from`, only once that sim player's orders are queued.
    fn tick(&mut self, from: Option<u8>) {
        if let Some(player) = from {
            wait("the client's orders to arrive", || {
                self.host
                    .poll_events()
                    .contains_queued(player)
                    .then_some(())
            });
        }
        let hash = Some(self.world.state_hash());
        let bundle = self.host.seal_and_broadcast_tick(self.world.tick, hash);
        for (player, cmds) in &bundle.player_commands {
            self.sealed.entry(*player).or_default().extend(cmds.iter().cloned());
        }
        lan_apply(&mut self.world, &bundle);
    }
}

trait Queued {
    fn contains_queued(&self, player: u8) -> bool;
}

impl Queued for Vec<HostEvent> {
    fn contains_queued(&self, player: u8) -> bool {
        self.iter().any(|e| matches!(e, HostEvent::CommandsQueued { player_id, count } if *player_id == player && *count > 0))
    }
}

/// One turn of a LAN match: both humans and the CPU order, the host seals, both step.
fn lan_turn(lan: &mut Lan, joiner: &mut Joiner, joiner_player: u8) {
    let tick = lan.world.tick;
    let cpu = lan.world.players.len() as u8 - 1;
    for local in [0, cpu] {
        let cmds = orders(&lan.world, local, tick);
        if !cmds.is_empty() {
            lan.host.submit_local_commands(local, cmds);
        }
    }
    // The joiner orders from what its own world shows.
    let cmds = orders(joiner.world.as_ref().expect("world"), joiner_player, tick);
    let waits = !cmds.is_empty();
    if waits {
        joiner.send(cmds);
    }
    lan.tick(waits.then_some(joiner_player));
    joiner.catch_up_to(lan.world.tick);
    assert_eq!(joiner.world.as_ref().unwrap().state_hash(), lan.world.state_hash(), "after tick {tick}");
}

/// BUG: a joining client's orders went out under its sim player number and the host, which
/// knows seats, refused them all. Here the joiner sits in seat 3 behind an empty seat 2, so
/// seat 3 is sim player 1: neither the same number nor one less.
#[test]
fn lan_joiner_orders_and_loadout_run_on_both_peers() {
    let mut lobby = lan_lobby();
    lobby.slots[1].controller = SlotController::LlmAi { model: "held".into() };
    let host = NetHost::bind("127.0.0.1:0", lobby).unwrap();
    let addr = host.local_addr().unwrap().to_string();
    let mut joiner = Joiner::join(&addr, "Anna", None);
    assert_eq!(joiner.seat, 3);
    host.update_slot(1, "aef".into(), 0, SlotController::Empty);

    host.start_match().expect("same build");
    let mut lan = Lan { world: lan_world(&host.lobby()), host, sealed: BTreeMap::new() };
    assert_eq!(lan.host.lobby().sim_seats(), [1, 3, 4]);
    wait("the match start", || {
        joiner.pump();
        joiner.world.is_some().then_some(())
    });

    // Tick 0: the loadouts.
    let (host_load, anna_load) = (loadout(Faction::Soviet), loadout(Faction::Wehrmacht));
    lan.host.submit_local_commands(0, vec![host_load.clone()]);
    joiner.send(vec![anna_load.clone()]);
    lan.tick(Some(1));
    joiner.catch_up_to(1);
    let SimCommand::SetRetailLoadout { commanders, bulletins } = &anna_load else { unreachable!() };
    for world in [&lan.world, joiner.world.as_ref().unwrap()] {
        assert_eq!(&world.players[1].retail_commanders, commanders);
        assert_eq!(&world.players[1].retail_bulletins, bulletins);
        assert!(world.players[0].retail_commanders[0].is_some());
        assert_ne!(world.players[0].retail_commanders, world.players[1].retail_commanders);
    }

    let before: Vec<(f32, f32)> = squads_of(&lan.world, 1).iter().map(|id| (lan.world.squads[id].x, lan.world.squads[id].z)).collect();
    while lan.world.tick < 400 {
        lan_turn(&mut lan, &mut joiner, 1);
    }
    let anna = &lan.sealed[&1];
    assert_eq!(anna[0], anna_load);
    assert!(anna.iter().any(|c| matches!(c, SimCommand::Produce { .. })));
    assert!(anna.iter().any(|c| matches!(c, SimCommand::Move { .. })));
    assert!(anna.iter().any(|c| matches!(c, SimCommand::AttackMove { .. })));
    assert_eq!(lan.sealed.keys().copied().collect::<BTreeSet<_>>(), BTreeSet::from([0, 1, 2]));
    let after: Vec<(f32, f32)> = squads_of(&lan.world, 1).iter().map(|id| (lan.world.squads[id].x, lan.world.squads[id].z)).collect();
    assert_ne!(before, after, "her squads went where she sent them");
    assert!(damage(&lan.world) > 0.0, "the armies fought");
    assert!(joiner.errors.is_empty(), "{:?}", joiner.errors);

    // Somebody else's seat stays out of reach.
    joiner.net.send_commands(1, vec![SimCommand::Stop { squad_id: 1 }]).unwrap();
    wait("the refusal", || {
        joiner.pump();
        joiner.errors.iter().any(|e| e.contains("does not belong to this connection")).then_some(())
    });
}

#[test]
fn lan_client_drops_rejoins_and_orders_again_in_step_with_the_host() {
    let mut lobby = lan_lobby();
    lobby.slots.remove(2);
    let host = NetHost::bind("127.0.0.1:0", lobby).unwrap();
    let addr = host.local_addr().unwrap().to_string();
    let mut joiner = Joiner::join(&addr, "Anna", None);
    host.start_match().expect("same build");
    let mut lan = Lan { world: lan_world(&host.lobby()), host, sealed: BTreeMap::new() };
    wait("the match start", || {
        joiner.pump();
        joiner.world.is_some().then_some(())
    });
    while lan.world.tick < 60 {
        lan_turn(&mut lan, &mut joiner, 1);
    }

    let token = joiner.token.clone();
    drop(joiner);
    wait("the drop", || {
        let events = lan.host.poll_events();
        events.iter().any(|e| matches!(e, HostEvent::PlayerDisconnected { player_id: 2, .. })).then_some(())
    });
    for _ in 0..50 {
        lan.tick(None);
    }

    // The host plays on while she connects and catches up, so ticks race her catch-up.
    let mut back = thread::scope(|scope| {
        let joining = scope.spawn(|| Joiner::join(&addr, "Anna", Some(token)));
        while !joining.is_finished() {
            lan.tick(None);
            thread::sleep(Duration::from_micros(200));
        }
        joining.join().expect("rejoined")
    });
    assert_eq!(back.seat, 2);
    back.catch_up_to(lan.world.tick);
    assert_eq!(back.world.as_ref().unwrap().state_hash(), lan.world.state_hash());

    let ordered = lan.sealed[&1].len();
    let until = lan.world.tick + 120;
    while lan.world.tick < until {
        lan_turn(&mut lan, &mut back, 1);
    }
    assert!(lan.sealed[&1].len() > ordered, "her orders count again");
    assert!(back.errors.is_empty(), "{:?}", back.errors);
}

// ---- Dedicated server --------------------------------------------------------------------

/// A session client as the game runs it: seats are mapped to sim players in seat order.
struct Node {
    peer: GamePeer,
    start: Option<SimWorld>,
    world: Option<SimWorld>,
    hashes: BTreeMap<u64, u64>,
    sealed: BTreeMap<u8, Vec<SimCommand>>,
    resyncs: Vec<ResyncBase>,
    errors: Vec<String>,
    desyncs: usize,
    gone: bool,
}

fn session_world(lobby: &SessionLobby) -> SimWorld {
    let players = lobby.seats.iter().map(|s| (s.team, Faction::from_code(&s.faction_code).expect("faction"))).collect();
    build_world(lobby.seed, players, &lobby.rules)
}

impl Node {
    fn connect(addr: &str, cfg: PeerConfig) -> Self {
        Self {
            peer: GamePeer::connect(addr, cfg).expect("connect"),
            start: None,
            world: None,
            hashes: BTreeMap::new(),
            sealed: BTreeMap::new(),
            resyncs: Vec::new(),
            errors: Vec::new(),
            desyncs: 0,
            gone: false,
        }
    }

    fn join(addr: &str, name: &str) -> Self {
        Self::connect(addr, PeerConfig { name: name.into(), ..PeerConfig::default() })
    }

    fn tick(&self) -> u64 {
        self.world.as_ref().map_or(0, |w| w.tick)
    }

    fn seat(&self) -> u8 {
        self.peer.player_id().expect("seated")
    }

    fn apply(&mut self, world: &mut SimWorld, bundle: &TickBundle) {
        assert_eq!(bundle.tick, world.tick + 1, "every tick once and in order");
        for (seat, cmds) in &bundle.player_commands {
            world.apply_commands(seat - 1, cmds);
            self.sealed.entry(*seat).or_default().extend(cmds.iter().cloned());
        }
        world.step();
        self.hashes.insert(world.tick, world.state_hash());
    }

    fn pump(&mut self) {
        for event in self.peer.poll() {
            match event {
                PeerEvent::Net(NetMsg::MatchStart { lobby }) => {
                    self.start = Some(session_world(&lobby));
                    self.world.clone_from(&self.start);
                }
                PeerEvent::Net(NetMsg::Tick(bundle)) => {
                    let mut world = self.world.take().expect("a world to step");
                    self.apply(&mut world, &bundle);
                    self.peer.report_hash(world.tick, world.state_hash());
                    self.world = Some(world);
                }
                PeerEvent::Net(NetMsg::SnapshotRequest { .. }) => {
                    let world = self.world.as_ref().expect("a world to send");
                    let bytes = world.snapshot_bytes().expect("snapshot");
                    let (tick, hash) = (world.tick, world.state_hash());
                    self.peer.provide_snapshot(tick, hash, bytes);
                }
                PeerEvent::Net(NetMsg::ResyncSnapshot { tick, state_hash, snapshot_bytes, catch_up, base, .. }) => {
                    let mut world = match base {
                        ResyncBase::Snapshot => SimWorld::from_snapshot_bytes(&snapshot_bytes).expect("restore"),
                        ResyncBase::KeepWorld => self.world.take().expect("a world to keep"),
                        ResyncBase::FromStart => self.start.clone().expect("the start world"),
                    };
                    let ok = base == ResyncBase::FromStart || (world.tick, world.state_hash()) == (tick, state_hash);
                    assert!(ok, "the sent world hashes as announced ({base:?})");
                    for bundle in &catch_up {
                        self.apply(&mut world, bundle);
                    }
                    self.resyncs.push(base);
                    self.peer.ack_resync(world.tick, world.state_hash(), ok);
                    self.world = Some(world);
                }
                PeerEvent::Net(NetMsg::DesyncDetected { .. }) => self.desyncs += 1,
                PeerEvent::Net(NetMsg::Error { message }) => self.errors.push(message),
                PeerEvent::Disconnected { .. } => self.gone = true,
                _ => {}
            }
        }
    }

    /// Order for `turn` from what this client's own world shows.
    fn order(&mut self, turn: u64) {
        let player = self.seat() - 1;
        let cmds = orders(self.world.as_ref().expect("world"), player, turn);
        if !cmds.is_empty() {
            self.peer.send_commands(cmds).expect("send");
        }
    }
}

fn pump_until(nodes: &mut [Node], what: &str, mut done: impl FnMut(&[Node]) -> bool) {
    wait(what, || {
        nodes.iter_mut().for_each(Node::pump);
        done(nodes).then_some(())
    });
}

fn session(tick_hz: u32) -> SessionConfig {
    SessionConfig { team_size: TeamSize::TwoVTwo, tick_hz, grace_ms: 200, hash_interval: 4, start_countdown_ms: 0, ..SessionConfig::default() }
}

/// Two friends on opposite teams join, ready up, and the lobby host starts.
fn two_friends(server: &GameServer) -> Vec<Node> {
    let addr = server.local_addr().to_string();
    let mut nodes = Vec::new();
    for name in ["Anna", "Ben"] {
        nodes.push(Node::join(&addr, name));
        pump_until(&mut nodes, "a seat", |ns| ns.last().unwrap().peer.player_id().is_some());
    }
    let teams: Vec<u8> = nodes.iter().map(|n| server.lobby().seat(n.seat()).unwrap().team).collect();
    assert_eq!(teams, [0, 1], "the first two seats are opponents");
    for node in &mut nodes {
        node.peer.send(NetMsg::SetReady { ready: true }).unwrap();
    }
    pump_until(&mut nodes, "both ready on both screens", |ns| {
        ns.iter().all(|n| n.peer.lobby().is_some_and(|l| l.occupied().count() == 2 && l.occupied().all(|s| s.ready)))
    });
    // Two of four seats are open, so the start is the lobby host's.
    nodes[0].peer.send(NetMsg::ForceStart).unwrap();
    pump_until(&mut nodes, "the match start", |ns| ns.iter().all(|n| n.start.is_some()));
    nodes
}

#[test]
fn two_clients_on_a_dedicated_server_stay_bit_identical() {
    let server = GameServer::bind("127.0.0.1:0", session(0), PrivateEloStore::in_memory()).unwrap();
    let mut nodes = two_friends(&server);
    let factions: Vec<Faction> = nodes[0].world.as_ref().unwrap().players.iter().map(|p| p.faction).collect();
    for node in &mut nodes {
        let load = loadout(factions[node.seat() as usize - 1]);
        node.peer.send_commands(vec![load]).unwrap();
    }
    for turn in 1..=400u64 {
        if turn > 1 {
            nodes.iter_mut().for_each(|n| n.order(turn));
        }
        // The relay queues orders as they come in: a ping back means it has them all.
        for (i, node) in nodes.iter_mut().enumerate() {
            node.peer.send(NetMsg::Ping { seq: i as u32 }).unwrap();
        }
        let mut answered = [false; 2];
        wait("the server to take the orders", || {
            for (i, node) in nodes.iter_mut().enumerate() {
                answered[i] |= node.peer.poll().iter().any(|e| matches!(e, PeerEvent::Net(NetMsg::Pong { .. })));
            }
            answered.iter().all(|&a| a).then_some(())
        });
        server.seal_tick().expect("a running match");
        pump_until(&mut nodes, "the tick on both", |ns| ns.iter().all(|n| n.tick() == turn));
        assert_eq!(nodes[0].hashes[&turn], nodes[1].hashes[&turn], "turn {turn}");
    }
    let (a, b) = (&nodes[0], &nodes[1]);
    assert_eq!(a.hashes, b.hashes);
    assert_eq!(a.hashes.len(), 400);
    assert_eq!(a.sealed, b.sealed);
    for (node, faction) in [(a, factions[0]), (b, factions[1])] {
        let seat = node.seat();
        let sent = &node.sealed[&seat];
        assert_eq!(sent[0], loadout(faction), "seat {seat}");
        assert!(sent.iter().any(|c| matches!(c, SimCommand::Produce { .. })));
        assert!(sent.iter().any(|c| matches!(c, SimCommand::AttackMove { .. })));
        assert!(node.errors.is_empty() && node.desyncs == 0, "{:?}", node.errors);
    }
    assert!(damage(a.world.as_ref().unwrap()) > 0.0, "the armies fought");
    // The server compared the same reports and agrees.
    pump_until(&mut nodes, "the server's own check", |_| server.verified_hash(396).is_some());
    assert_eq!(server.verified_hash(396), Some(nodes[0].hashes[&396]));
    // And either client knows how far away it is.
    let ping = wait("a ping", || {
        nodes.iter_mut().for_each(Node::pump);
        nodes[1].peer.ping_ms()
    });
    assert!(ping < 1000, "{ping} ms on loopback");
}

#[test]
fn a_dropped_client_returns_to_the_running_match_and_stays_identical() {
    // A restarted game has only its token; a cut line still has its world.
    for keeps_world in [false, true] {
        let server = GameServer::bind("127.0.0.1:0", session(60), PrivateEloStore::in_memory()).unwrap();
        let addr = server.local_addr().to_string();
        let mut nodes = two_friends(&server);
        nodes.iter_mut().for_each(|n| n.order(4));
        // Stop on a tick both report, so the server knows the world he leaves with.
        pump_until(&mut nodes, "some play", |ns| ns[1].tick() >= 30 && ns[1].tick() % 4 == 0);

        let mut dropped = nodes.pop().unwrap();
        let token = dropped.peer.reconnect_token().expect("token");
        dropped.peer.close();
        // Anna fights on through the grace window and the AI takeover.
        nodes[0].order(40);
        pump_until(&mut nodes, "the AI takeover", |ns| {
            ns[0].sealed.get(&2).is_some_and(|c| c.contains(&SimCommand::SetAiTakeover { enabled: true }))
        });
        let away_until = nodes[0].tick() + 20;
        pump_until(&mut nodes, "play without him", |ns| ns[0].tick() >= away_until);

        let resume = dropped
            .world
            .as_ref()
            .filter(|_| keeps_world)
            .map(|w| ResumePoint { tick: w.tick, state_hash: w.state_hash() });
        let mut back = Node::connect(
            &addr,
            PeerConfig { name: "Ben".into(), reconnect_token: Some(token), resume, ..PeerConfig::default() },
        );
        back.world = dropped.world.take().filter(|_| keeps_world);
        nodes.push(back);
        pump_until(&mut nodes, "the handback", |ns| {
            ns.iter().all(|n| n.sealed.get(&2).is_some_and(|c| c.contains(&SimCommand::SetAiTakeover { enabled: false })))
                || (ns[0].sealed[&2].contains(&SimCommand::SetAiTakeover { enabled: false }) && !ns[1].resyncs.is_empty())
        });
        assert_eq!(nodes[1].seat(), 2, "his own seat");
        let base = if keeps_world { ResyncBase::KeepWorld } else { ResyncBase::Snapshot };
        assert_eq!(nodes[1].resyncs, [base]);
        pump_until(&mut nodes, "his seat to be live", |_| {
            server.lobby().seat(2).unwrap().status == SeatStatus::Connected
        });

        // His orders count again, on both screens.
        // The squad he started with names them: the server ticks on in real time while he is
        // away, so on a busy machine Anna may have killed all he had by now.
        let mark = SimCommand::Stop { squad_id: squads_of(nodes[0].start.as_ref().unwrap(), 1)[0] };
        nodes[1].peer.send_commands(vec![mark.clone()]).unwrap();
        nodes.iter_mut().for_each(|n| n.order(80));
        pump_until(&mut nodes, "his orders", |ns| {
            ns.iter().all(|n| n.sealed.get(&2).is_some_and(|c| c.contains(&mark)))
        });
        let from = nodes[0].tick();
        pump_until(&mut nodes, "more play", |ns| ns.iter().all(|n| n.tick() >= from + 120));
        let shared: Vec<u64> = nodes[1].hashes.keys().copied().filter(|t| nodes[0].hashes.contains_key(t)).collect();
        assert!(shared.len() >= 120, "{}", shared.len());
        for tick in shared {
            assert_eq!(nodes[0].hashes[&tick], nodes[1].hashes[&tick], "tick {tick}");
        }
        assert!(nodes.iter().all(|n| n.desyncs == 0 && n.errors.is_empty()));
    }
}

// ---- Builds ------------------------------------------------------------------------------

#[test]
fn another_build_cannot_start_or_rejoin_a_session_match() {
    let server = GameServer::bind("127.0.0.1:0", session(0), PrivateEloStore::in_memory()).unwrap();
    let addr = server.local_addr().to_string();
    let old = || PeerConfig { name: "Ben".into(), client_version: OLD_BUILD.into(), ..PeerConfig::default() };
    let mut nodes = vec![Node::join(&addr, "Anna"), Node::connect(&addr, old())];
    pump_until(&mut nodes, "both in the lobby", |ns| {
        ns.iter().all(|n| n.peer.lobby().is_some_and(|l| l.occupied().count() == 2))
    });
    let host = nodes[0].peer.lobby().unwrap().lobby_host.unwrap();
    let host = nodes.iter().position(|n| n.seat() == host).unwrap();
    nodes[host].peer.send(NetMsg::ForceStart).unwrap();
    pump_until(&mut nodes, "the refusal on both screens", |ns| ns.iter().all(|n| !n.errors.is_empty()));
    for node in &nodes {
        let why = &node.errors[0];
        assert!(why.starts_with("version mismatch:") && why.contains("v0.64.0 (0ddba11)"), "{why}");
        assert!(node.start.is_none());
    }
    assert_eq!(server.lobby().phase, SessionPhase::Lobby);
    drop(nodes);

    let server = GameServer::bind("127.0.0.1:0", session(0), PrivateEloStore::in_memory()).unwrap();
    let addr = server.local_addr().to_string();
    let mut nodes = two_friends(&server);
    let mut ben = nodes.pop().unwrap();
    let token = ben.peer.reconnect_token();
    ben.peer.close();
    let mut back = vec![Node::connect(&addr, PeerConfig { reconnect_token: token, ..old() })];
    pump_until(&mut back, "the refusal", |ns| ns[0].gone);
    let why = &back[0].errors[0];
    assert!(why.starts_with("version mismatch: this match runs") && why.contains("to rejoin"), "{why}");
    assert_eq!(back[0].peer.player_id(), None);
    // The seat is still his on the right build.
    let same = PeerConfig { name: "Ben".into(), reconnect_token: token, ..PeerConfig::default() };
    nodes.push(Node::connect(&addr, same));
    pump_until(&mut nodes, "his seat back", |ns| ns[1].peer.player_id() == Some(2));
}

#[test]
fn another_build_cannot_start_or_rejoin_a_lan_match() {
    let host = NetHost::bind("127.0.0.1:0", lan_lobby()).unwrap();
    let addr = host.local_addr().unwrap().to_string();
    let collect = |net: &NetClient, what: &str| {
        wait(what, || net.poll_messages().into_iter().find_map(|m| match m {
            ServerMsg::Error { message } => Some(message),
            _ => None,
        }))
    };
    let old = NetClient::connect_as(&addr, "Anna", None, OLD_BUILD.into()).unwrap();
    wait("her seat", || (host.lobby().slots[1].client_version == OLD_BUILD).then_some(()));
    let refused = host.start_match().unwrap_err();
    assert!(refused.starts_with("version mismatch:") && refused.contains("Anna"), "{refused}");
    assert_eq!(collect(&old, "the reason"), refused);
    assert!(!host.lobby().started);
    drop(old);
    wait("her leaving", || {
        host.poll_events().iter().any(|e| matches!(e, HostEvent::PlayerDisconnected { .. })).then_some(())
    });

    let ben = Joiner::join(&addr, "Ben", None);
    let seat = ben.seat;
    host.start_match().expect("same build");
    let token = ben.token.clone();
    drop(ben);
    let back = NetClient::connect_as(&addr, "Ben", Some(token.clone()), OLD_BUILD.into()).unwrap();
    let why = collect(&back, "the refusal");
    assert!(why.starts_with("version mismatch: this match runs") && why.contains("to rejoin"), "{why}");
    assert_eq!(Joiner::join(&addr, "Ben", Some(token)).seat, seat);
}

/// A build with messages this server does not know used to be cut off without a word.
#[test]
fn a_client_the_server_cannot_read_is_told_why_before_it_is_dropped() {
    let server = GameServer::bind("127.0.0.1:0", session(0), PrivateEloStore::in_memory()).unwrap();
    let mut sock = TcpStream::connect(server.local_addr()).unwrap();
    sock.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let frame = br#"{"Session":{"HelloFromTheFuture":{"name":"Zoe"}}}"#;
    sock.write_all(&(frame.len() as u32).to_be_bytes()).unwrap();
    sock.write_all(frame).unwrap();
    let mut answer = Vec::new();
    sock.read_to_end(&mut answer).expect("a clean close");
    let text = String::from_utf8_lossy(&answer);
    assert!(text.contains("version mismatch") && text.contains("run the same POZ2 build"), "{text}");
}
