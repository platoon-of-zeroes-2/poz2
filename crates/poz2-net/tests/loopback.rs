//! Milestone 40 loopback integration tests: real TCP sockets on 127.0.0.1.
//!
//! Each peer drives a tiny deterministic `ToyWorld` in place of `SimWorld` (the session layer
//! treats snapshots as opaque bytes), applying every sealed bundle strictly in order, reporting
//! its hash, answering snapshot requests and loading resync snapshots, exactly as the game
//! client does.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::thread;
use std::time::{Duration, Instant};

use poz2_net::{
    DraftAction, DraftMode, DraftPhase, GamePeer, GameServer, NetMsg, PeerConfig, PeerEvent,
    PrivateEloStore, ResyncBase, ResyncReason, SeatStatus, ServerEvent, SessionConfig,
    SessionLobby, SessionPhase, TeamSize, TickBundle,
};
use poz2_sim::SimCommand;
use serde::{Deserialize, Serialize};

const LONG: Duration = Duration::from_secs(30);

fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Stand-in for `SimWorld`: a hash chain over every bundle plus per-player AI takeover flags.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct ToyWorld {
    tick: u64,
    acc: u64,
    ai: BTreeMap<u8, bool>,
}

impl ToyWorld {
    fn new(seed: u64) -> Self {
        Self {
            tick: 0,
            acc: mix(seed),
            ai: BTreeMap::new(),
        }
    }

    fn apply(&mut self, bundle: &TickBundle) -> Result<(), String> {
        if bundle.tick != self.tick + 1 {
            return Err(format!(
                "gap: world at {} got bundle {}",
                self.tick, bundle.tick
            ));
        }
        self.acc = mix(self.acc ^ bundle.tick);
        for (pid, cmds) in &bundle.player_commands {
            let text = serde_json::to_string(cmds).unwrap();
            let mut fnv = 0xCBF2_9CE4_8422_2325u64;
            for byte in text.bytes() {
                fnv = (fnv ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3);
            }
            self.acc = mix(self.acc ^ u64::from(*pid) ^ fnv);
            for cmd in cmds {
                if let SimCommand::SetAiTakeover { enabled } = cmd {
                    self.ai.insert(*pid, *enabled);
                }
            }
        }
        self.tick = bundle.tick;
        Ok(())
    }

    fn hash(&self) -> u64 {
        let mut h = mix(self.acc ^ self.tick);
        for (pid, on) in &self.ai {
            h = mix(h ^ (u64::from(*pid) << 1 | u64::from(*on)));
        }
        h
    }
}

struct Node {
    peer: GamePeer,
    world: Option<ToyWorld>,
    seed: u64,
    hashes: BTreeMap<u64, u64>,
    bundles: BTreeMap<u64, TickBundle>,
    errors: Vec<String>,
    corrupt_at: Option<u64>,
    log: Vec<PeerEvent>,
    resyncs: Vec<(ResyncReason, ResyncBase)>,
    promoted: Option<SocketAddr>,
}

impl Node {
    fn new(peer: GamePeer) -> Self {
        Self {
            peer,
            world: None,
            seed: 0,
            hashes: BTreeMap::new(),
            bundles: BTreeMap::new(),
            errors: Vec::new(),
            corrupt_at: None,
            log: Vec::new(),
            resyncs: Vec::new(),
            promoted: None,
        }
    }

    fn tick(&self) -> u64 {
        self.world.as_ref().map_or(0, |w| w.tick)
    }

    fn pid(&self) -> u8 {
        self.peer.player_id().expect("seated")
    }

    fn send(&mut self, msg: NetMsg) {
        self.peer.send(msg).expect("send");
    }

    fn apply(&mut self, bundle: &TickBundle) {
        let Some(world) = self.world.as_mut() else {
            self.errors
                .push(format!("tick {} before any world", bundle.tick));
            return;
        };
        if let Err(err) = world.apply(bundle) {
            self.errors.push(err);
            return;
        }
        self.bundles.insert(bundle.tick, bundle.clone());
        if self.corrupt_at == Some(world.tick) {
            world.acc ^= 0x0BAD;
            self.corrupt_at = None;
        }
        let hash = world.hash();
        let tick = world.tick;
        self.hashes.insert(tick, hash);
        self.peer.report_hash(tick, hash);
    }

    fn pump(&mut self) {
        for event in self.peer.poll() {
            match &event {
                PeerEvent::Net(NetMsg::Welcome { lobby, .. }) => self.seed = lobby.seed,
                PeerEvent::Net(NetMsg::MatchStart { lobby }) => {
                    self.seed = lobby.seed;
                    self.world = Some(ToyWorld::new(lobby.seed));
                    self.hashes.clear();
                    self.bundles.clear();
                }
                PeerEvent::Net(NetMsg::Tick(bundle)) => self.apply(bundle),
                PeerEvent::Net(NetMsg::SnapshotRequest { .. }) => {
                    if let Some(world) = &self.world {
                        let bytes = serde_json::to_vec(world).unwrap();
                        let (tick, hash) = (world.tick, world.hash());
                        self.peer.provide_snapshot(tick, hash, bytes);
                    }
                }
                PeerEvent::Net(NetMsg::ResyncSnapshot {
                    tick,
                    state_hash,
                    snapshot_bytes,
                    catch_up,
                    base,
                    reason,
                }) => {
                    let mut world = match base {
                        ResyncBase::Snapshot => {
                            serde_json::from_slice::<ToyWorld>(snapshot_bytes).unwrap()
                        }
                        ResyncBase::KeepWorld => self.world.clone().expect("world to keep"),
                        ResyncBase::FromStart => ToyWorld::new(self.seed),
                    };
                    let ok = *base == ResyncBase::FromStart
                        || (world.tick == *tick && world.hash() == *state_hash);
                    // Anything this peer hashed at or after the base tick came from the old
                    // (possibly divergent) world.
                    self.hashes.retain(|t, _| *t < world.tick);
                    self.bundles.retain(|t, _| *t <= world.tick);
                    if world.tick > 0 {
                        self.hashes.insert(world.tick, world.hash());
                    }
                    for bundle in catch_up {
                        if let Err(err) = world.apply(bundle) {
                            self.errors.push(err);
                        }
                        self.bundles.insert(bundle.tick, bundle.clone());
                        self.hashes.insert(world.tick, world.hash());
                    }
                    self.resyncs.push((*reason, *base));
                    self.peer.ack_resync(world.tick, world.hash(), ok);
                    self.world = Some(world);
                }
                PeerEvent::PromoteRequired { .. } => {
                    let world = self.world.clone().expect("world to promote");
                    let addr = self
                        .peer
                        .promote_to_host(
                            world.tick,
                            world.hash(),
                            serde_json::to_vec(&world).unwrap(),
                        )
                        .expect("promote");
                    self.promoted = Some(addr);
                }
                _ => {}
            }
            self.log.push(event);
        }
    }

    fn saw(&self, pred: impl Fn(&NetMsg) -> bool) -> bool {
        self.log
            .iter()
            .any(|event| matches!(event, PeerEvent::Net(msg) if pred(msg)))
    }

    fn last_lobby(&self) -> SessionLobby {
        self.peer.lobby().cloned().expect("lobby")
    }

    fn takeover_tick(&self, pid: u8, enabled: bool) -> Option<u64> {
        let want = (pid, vec![SimCommand::SetAiTakeover { enabled }]);
        self.bundles
            .values()
            .find(|bundle| bundle.player_commands.contains(&want))
            .map(|bundle| bundle.tick)
    }
}

fn session(size: TeamSize, tick_hz: u32) -> SessionConfig {
    SessionConfig {
        team_size: size,
        tick_hz,
        grace_ms: 300,
        hash_interval: 8,
        snapshot_timeout_ms: 1_000,
        // Live spectators; `delayed_spectators.rs` tests the delay.
        spectator_delay_ticks: 0,
        start_countdown_ms: 0,
        ..SessionConfig::default()
    }
}

fn peer_cfg(name: &str, failover: bool) -> PeerConfig {
    PeerConfig {
        name: name.to_string(),
        failover_listen: failover.then(|| "127.0.0.1:0".to_string()),
        failover_template: SessionConfig {
            grace_ms: 300,
            snapshot_timeout_ms: 1_000,
            start_countdown_ms: 0,
            ..SessionConfig::default()
        },
        target_timeout: Duration::from_secs(2),
        ..PeerConfig::default()
    }
}

fn pump_until(nodes: &mut [Node], what: &str, mut done: impl FnMut(&mut [Node]) -> bool) {
    let start = Instant::now();
    loop {
        for node in nodes.iter_mut() {
            node.pump();
        }
        if done(nodes) {
            return;
        }
        if start.elapsed() > LONG {
            let ticks: Vec<u64> = nodes.iter().map(Node::tick).collect();
            let errors: Vec<&Vec<String>> = nodes.iter().map(|n| &n.errors).collect();
            panic!("timed out waiting for {what}; ticks {ticks:?}, errors {errors:?}");
        }
        thread::sleep(Duration::from_millis(1));
    }
}

fn join_all(addr: &str, count: usize, failover: bool) -> Vec<Node> {
    let mut nodes: Vec<Node> = Vec::new();
    for index in 0..count {
        let name = format!("p{}", index + 1);
        let peer = GamePeer::connect(addr, peer_cfg(&name, failover)).expect("connect");
        nodes.push(Node::new(peer));
        pump_until(&mut nodes, "welcome", |ns| {
            ns[index].peer.player_id().is_some()
        });
    }
    for (index, node) in nodes.iter().enumerate() {
        assert_eq!(node.pid(), index as u8 + 1, "seats fill in join order");
    }
    nodes
}

fn start(nodes: &mut [Node]) {
    nodes[0].send(NetMsg::ForceStart);
    pump_until(nodes, "match start", |ns| {
        ns.iter().all(|n| n.world.is_some())
    });
}

fn wait_ticks(nodes: &mut [Node], tick: u64) {
    pump_until(nodes, &format!("tick {tick}"), |ns| {
        ns.iter().all(|n| n.tick() >= tick)
    });
}

/// Every tick at or after `from` that all nodes hashed must hash the same everywhere.
fn assert_consistent(nodes: &[Node], from: u64) -> usize {
    let mut compared = 0;
    for (tick, hash) in nodes[0].hashes.range(from..) {
        if nodes.iter().all(|n| n.hashes.contains_key(tick)) {
            if nodes.iter().any(|node| node.hashes[tick] != *hash) {
                let detail: Vec<String> = nodes
                    .iter()
                    .map(|n| {
                        format!(
                            "pid {:?} hash {} resyncs {:?} bundle {:?} log {:?}",
                            n.peer.player_id(),
                            n.hashes[tick],
                            n.resyncs,
                            n.bundles.get(tick),
                            n.log
                                .iter()
                                .filter(|e| !matches!(
                                    e,
                                    PeerEvent::Net(NetMsg::Tick(_) | NetMsg::Lobby(_))
                                ))
                                .map(|e| format!("{e:?}").chars().take(160).collect::<String>())
                                .collect::<Vec<_>>()
                        )
                    })
                    .collect();
                panic!("hash mismatch at tick {tick}:\n{}", detail.join("\n"));
            }
            compared += 1;
        }
    }
    compared
}

fn assert_clean(nodes: &[Node]) {
    for node in nodes {
        assert!(node.errors.is_empty(), "peer errors: {:?}", node.errors);
    }
}

fn agree_after(nodes: &mut [Node], from: u64, count: usize, what: &str) {
    pump_until(nodes, what, |ns| assert_consistent(ns, from) >= count);
}

#[test]
fn lockstep_relay_2v2_and_4v4_with_hash_agreement_and_spectator() {
    for size in [TeamSize::TwoVTwo, TeamSize::FourVFour] {
        let server = GameServer::bind(
            "127.0.0.1:0",
            session(size, 60),
            PrivateEloStore::in_memory(),
        )
        .unwrap();
        let addr = server.local_addr().to_string();
        let mut nodes = join_all(&addr, size.seats(), false);
        start(&mut nodes);
        for (index, node) in nodes.iter_mut().enumerate() {
            node.peer
                .send_commands(vec![SimCommand::Stop {
                    squad_id: 100 + index as u32,
                }])
                .unwrap();
        }
        wait_ticks(&mut nodes, 40);

        for tick in 1..=40u64 {
            let first = &nodes[0].bundles[&tick];
            for node in &nodes[1..] {
                assert_eq!(
                    &node.bundles[&tick],
                    first,
                    "{} bundle {tick}",
                    size.label()
                );
                assert_eq!(node.hashes[&tick], nodes[0].hashes[&tick]);
            }
        }
        for (index, node) in nodes.iter().enumerate() {
            let want = (
                node.pid(),
                vec![SimCommand::Stop {
                    squad_id: 100 + index as u32,
                }],
            );
            let landed = nodes[0]
                .bundles
                .values()
                .filter(|b| b.player_commands.contains(&want))
                .count();
            assert_eq!(
                landed,
                1,
                "{} command of seat {} relayed once",
                size.label(),
                node.pid()
            );
        }
        let probe = nodes[0].hashes[&32];
        pump_until(&mut nodes, "server verified tick 32", |_| {
            server.verified_hash(32).is_some()
        });
        assert_eq!(server.verified_hash(32), Some(probe));
        assert!(
            nodes
                .iter()
                .all(|n| !n.saw(|m| matches!(m, NetMsg::DesyncDetected { .. })))
        );

        if size == TeamSize::TwoVTwo {
            let spectator = GamePeer::connect(
                &addr,
                PeerConfig {
                    name: "watcher".to_string(),
                    spectator: true,
                    ..PeerConfig::default()
                },
            )
            .unwrap();
            nodes.push(Node::new(spectator));
            let target = server.current_tick() + 24;
            wait_ticks(&mut nodes, target);
            let watcher = nodes.last().unwrap();
            assert_eq!(watcher.peer.player_id(), None);
            assert_eq!(
                watcher.resyncs,
                vec![(ResyncReason::Spectator, ResyncBase::Snapshot)]
            );
            assert!(nodes[0].saw(
                |m| matches!(m, NetMsg::SpectatorJoin { name, spectators: 1 } if name == "watcher")
            ));
            agree_after(&mut nodes, target - 8, 4, "spectator agrees");
        }
        assert_clean(&nodes);
    }
}

#[test]
fn disconnect_ai_takeover_then_reconnect_snapshot_handback() {
    let server = GameServer::bind(
        "127.0.0.1:0",
        session(TeamSize::TwoVTwo, 60),
        PrivateEloStore::in_memory(),
    )
    .unwrap();
    let addr = server.local_addr().to_string();
    let mut nodes = join_all(&addr, 4, false);
    start(&mut nodes);
    wait_ticks(&mut nodes, 16);

    let token = nodes[2].peer.reconnect_token().expect("token");
    let dropped = nodes.remove(2);
    let drop_tick = dropped.tick();
    drop(dropped);

    pump_until(&mut nodes, "AI takeover of seat 3", |ns| {
        ns.iter().all(|n| n.takeover_tick(3, true).is_some())
    });
    let takeover = nodes[0].takeover_tick(3, true).unwrap();
    assert!(
        takeover > drop_tick + 5,
        "grace window first ({drop_tick} -> {takeover})"
    );
    assert_eq!(
        server.lobby().seat(3).unwrap().status,
        SeatStatus::AiTakeover
    );
    // No freeze: the other three keep advancing while seat 3 is AI-driven.
    wait_ticks(&mut nodes, takeover + 30);

    let back = GamePeer::connect(
        &addr,
        PeerConfig {
            name: "p3".to_string(),
            reconnect_token: Some(token),
            ..PeerConfig::default()
        },
    )
    .unwrap();
    nodes.insert(2, Node::new(back));
    pump_until(&mut nodes, "handback", |ns| {
        ns.iter().all(|n| n.takeover_tick(3, false).is_some())
    });
    let handback = nodes[0].takeover_tick(3, false).unwrap();
    assert_eq!(nodes[2].pid(), 3);
    assert_eq!(
        nodes[2].resyncs,
        vec![(ResyncReason::Reconnect, ResyncBase::Snapshot)]
    );
    let seat = server.lobby().seat(3).cloned().unwrap();
    assert_eq!(seat.status, SeatStatus::Connected);
    assert!(!seat.ai_takeover);
    assert!(nodes[2].world.as_ref().unwrap().ai.get(&3) == Some(&false));
    agree_after(&mut nodes, handback, 4, "all four agree after handback");
    assert_clean(&nodes);
}

#[test]
fn desync_is_healed_with_resync_snapshot() {
    let server = GameServer::bind(
        "127.0.0.1:0",
        session(TeamSize::TwoVTwo, 60),
        PrivateEloStore::in_memory(),
    )
    .unwrap();
    let addr = server.local_addr().to_string();
    let mut nodes = join_all(&addr, 4, false);
    nodes[2].corrupt_at = Some(20);
    start(&mut nodes);
    let mut events = Vec::new();
    pump_until(&mut nodes, "desync healed", |_| {
        events.extend(server.poll_events());
        events.iter().any(|e| {
            matches!(
                e,
                ServerEvent::Resynced {
                    player_id: Some(3),
                    reason: ResyncReason::Desync,
                    ..
                }
            )
        })
    });
    let detected = events
        .iter()
        .find_map(|e| match e {
            ServerEvent::DesyncDetected {
                tick,
                player_id: 3,
                expected,
                got,
            } => Some((*tick, *expected, *got)),
            _ => None,
        })
        .expect("desync detected");
    assert_eq!(
        detected.0, 24,
        "first hash report after the corruption at tick 20"
    );
    assert_eq!(detected.1, nodes[0].hashes[&24]);
    assert_ne!(detected.1, detected.2);
    assert_eq!(
        nodes[2].resyncs,
        vec![(ResyncReason::Desync, ResyncBase::Snapshot)]
    );
    pump_until(&mut nodes, "everyone heard about the desync", |ns| {
        ns.iter()
            .all(|n| n.saw(|m| matches!(m, NetMsg::DesyncDetected { player_id: 3, .. })))
    });
    let healed_from = nodes[2].tick();
    agree_after(&mut nodes, healed_from, 4, "agreement after resync");
    assert_eq!(
        server.lobby().seat(3).unwrap().status,
        SeatStatus::Connected
    );
    assert!(
        server.lobby().phase == SessionPhase::InMatch,
        "the match never stopped"
    );
    assert_clean(&nodes);
}

#[test]
fn dedicated_host_drop_fails_over_to_lowest_peer() {
    let server = GameServer::bind(
        "127.0.0.1:0",
        session(TeamSize::TwoVTwo, 60),
        PrivateEloStore::in_memory(),
    )
    .unwrap();
    let addr = server.local_addr().to_string();
    let mut nodes = join_all(&addr, 4, true);
    start(&mut nodes);
    wait_ticks(&mut nodes, 24);
    pump_until(&mut nodes, "full roster", |ns| {
        ns.iter().all(|n| n.peer.roster().len() == 4)
    });
    let roster: Vec<u8> = nodes[1].peer.roster().iter().map(|(pid, _)| *pid).collect();
    assert_eq!(roster, vec![1, 2, 3, 4]);
    let elected_addr = nodes[0].peer.failover_addr().unwrap().to_string();

    drop(server);
    pump_until(&mut nodes, "failover to seat 1", |ns| {
        ns[0].promoted.is_some()
            && ns[1..].iter().all(|n| {
                n.peer.host_addr() == elected_addr
                    && n.peer.is_connected()
                    && !n.peer.is_failing_over()
            })
    });
    for node in &nodes {
        assert!(node.log.contains(&PeerEvent::HostLost { elected: Some(1) }));
    }
    let new_host = nodes[0].peer.hosted().expect("seat 1 hosts");
    let seeded_at = new_host.current_tick();
    assert_eq!(new_host.phase(), SessionPhase::InMatch);
    wait_ticks(&mut nodes, seeded_at + 40);
    agree_after(
        &mut nodes,
        seeded_at + 8,
        4,
        "agreement on the failover host",
    );
    let new_host = nodes[0].peer.hosted().unwrap();
    assert!(new_host.current_tick() >= seeded_at + 40);
    assert_clean(&nodes);
}

#[test]
fn client_host_drop_fails_over_and_ai_takes_the_dead_hosts_army() {
    let host = GamePeer::host(
        "127.0.0.1:0",
        session(TeamSize::TwoVTwo, 60),
        PrivateEloStore::in_memory(),
        peer_cfg("host", false),
    )
    .unwrap();
    let addr = host.hosted().unwrap().local_addr().to_string();
    let mut nodes = vec![Node::new(host)];
    pump_until(&mut nodes, "host seated", |ns| {
        ns[0].peer.player_id() == Some(1)
    });
    for index in 1..4 {
        let name = format!("p{}", index + 1);
        nodes.push(Node::new(
            GamePeer::connect(&addr, peer_cfg(&name, true)).unwrap(),
        ));
        pump_until(&mut nodes, "welcome", |ns| {
            ns[index].peer.player_id().is_some()
        });
    }
    start(&mut nodes);
    wait_ticks(&mut nodes, 24);
    pump_until(&mut nodes, "roster without the host", |ns| {
        ns[1].peer.roster().len() == 3
    });
    let roster: Vec<u8> = nodes[1].peer.roster().iter().map(|(pid, _)| *pid).collect();
    assert_eq!(
        roster,
        vec![2, 3, 4],
        "the hosting seat is never a failover candidate"
    );

    let host = nodes.remove(0);
    drop(host);
    pump_until(&mut nodes, "failover to seat 2", |ns| {
        ns[0].promoted.is_some()
            && ns
                .iter()
                .all(|n| n.peer.is_connected() && !n.peer.is_failing_over())
    });
    assert_eq!(nodes[0].pid(), 2);
    pump_until(&mut nodes, "AI takes the dead host's army", |ns| {
        ns.iter().all(|n| n.takeover_tick(1, true).is_some())
    });
    let takeover = nodes[0].takeover_tick(1, true).unwrap();
    wait_ticks(&mut nodes, takeover + 24);
    agree_after(&mut nodes, takeover, 3, "survivors agree");
    assert_clean(&nodes);
}

#[test]
fn roll_until_ready_with_vetoes_and_swap_then_elo_and_rematch_swapping_sides() {
    let server = GameServer::bind(
        "127.0.0.1:0",
        session(TeamSize::TwoVTwo, 0),
        PrivateEloStore::in_memory(),
    )
    .unwrap();
    let addr = server.local_addr().to_string();
    let mut nodes = join_all(&addr, 4, false);
    nodes[0].send(NetMsg::StartDraft {
        mode: DraftMode::RollUntilReady,
    });
    pump_until(&mut nodes, "draft", |ns| {
        ns.iter().all(|n| n.last_lobby().draft.is_some())
    });
    let first_map = nodes[1].last_lobby().map.unwrap();
    nodes[1].send(NetMsg::Draft(DraftAction::Veto {
        map: first_map.clone(),
    }));
    pump_until(&mut nodes, "veto re-picks the map", |ns| {
        let lobby = ns[0].last_lobby();
        lobby.map.as_ref() != Some(&first_map)
            && lobby
                .draft
                .unwrap()
                .vetoes
                .get(&2)
                .is_some_and(|v| v.contains(&first_map))
    });

    let draft = nodes[0].last_lobby().draft.unwrap();
    let (a, b) = (draft.teams[0][0], draft.teams[1][0]);
    nodes[2].send(NetMsg::Draft(DraftAction::Swap { a, b }));
    pump_until(&mut nodes, "non-host swap refused", |ns| {
        ns[2].saw(|m| matches!(m, NetMsg::Error { message } if message.contains("lobby host")))
    });
    nodes[0].send(NetMsg::Draft(DraftAction::Swap { a, b }));
    pump_until(&mut nodes, "host swap", |ns| {
        ns[3].last_lobby().draft.unwrap().teams[1].contains(&a)
    });

    for node in nodes.iter_mut() {
        let pid = node.pid();
        node.send(NetMsg::SetLoadout {
            faction_code: None,
            commanders: Some(vec![format!("commander_{pid}")]),
            bulletins: Some(vec![format!("bulletin_{pid}")]),
        });
    }
    pump_until(&mut nodes, "loadouts", |_| {
        server.lobby().seats.iter().all(|s| s.commanders.len() == 1)
    });
    for node in nodes.iter_mut() {
        node.send(NetMsg::SetReady { ready: true });
    }
    pump_until(&mut nodes, "match start", |ns| {
        ns.iter().all(|n| n.world.is_some())
    });
    let lobby = nodes[0].last_lobby();
    assert_eq!(lobby.phase, SessionPhase::InMatch);
    assert_ne!(lobby.map.as_ref(), Some(&first_map));
    assert_eq!(
        lobby.seat(a).unwrap().team,
        1,
        "host swap survived to launch"
    );
    assert!(nodes[0].saw(|m| matches!(m, NetMsg::ReadyCheck { .. })));

    for node in nodes.iter_mut().take(3) {
        node.send(NetMsg::ReportResult { winning_team: 0 });
    }
    pump_until(&mut nodes, "result and private elo", |ns| {
        ns.iter().all(|n| {
            n.saw(|m| matches!(m, NetMsg::MatchFinished { .. }))
                && n.saw(|m| matches!(m, NetMsg::PrivateEloStore { .. }))
        })
    });
    for node in &nodes {
        let team = node.last_lobby().seat(node.pid()).unwrap().team;
        let elo = node
            .log
            .iter()
            .find_map(|e| match e {
                PeerEvent::Net(NetMsg::PrivateEloStore {
                    rating,
                    delta,
                    games,
                    public_board,
                }) => Some((*rating, *delta, *games, public_board.clone())),
                _ => None,
            })
            .unwrap();
        let want = if team == 0 { 12.0 } else { -12.0 };
        assert!((elo.1 - want).abs() < 1e-9, "K=24 even-teams delta");
        assert!((elo.0 - (1000.0 + want)).abs() < 1e-9);
        assert_eq!(elo.2, 1);
        assert!(elo.3.is_empty(), "nobody opted into the public board");
        assert!(node.saw(|m| matches!(m, NetMsg::MatchFinished { winning_team: 0 })));
    }

    nodes[0].send(NetMsg::RequestRematch { swap_sides: true });
    pump_until(&mut nodes, "rematch", |ns| {
        ns.iter().all(|n| {
            n.saw(|m| {
                matches!(
                    m,
                    NetMsg::Rematch {
                        swap_sides: true,
                        ..
                    }
                )
            })
        })
    });
    let before = lobby;
    let after = nodes[1].last_lobby();
    assert!(after.sides_swapped);
    assert_eq!(after.phase, SessionPhase::Lobby);
    let my_team = after.seat(nodes[1].pid()).unwrap().team;
    for seat in &after.seats {
        let old = before.seat(seat.player_id).unwrap();
        assert_eq!(seat.team, old.team);
        // Back in the lobby loadouts can change again: the other team's are withheld.
        assert_eq!(seat.loadout_hidden(), seat.team != my_team);
        if seat.team == my_team {
            assert_eq!(seat.commanders, old.commanders, "commanders kept");
            assert_eq!(seat.bulletins, old.bulletins, "bulletins kept");
            assert_eq!(seat.faction_code, old.faction_code);
        }
        let per_team = 2;
        assert_eq!(
            seat.start_position,
            (old.start_position + per_team) % (2 * per_team)
        );
    }
    for node in nodes.iter_mut() {
        node.world = None;
        node.send(NetMsg::SetReady { ready: true });
    }
    pump_until(&mut nodes, "rematch start", |ns| {
        ns.iter().all(|n| n.world.is_some())
    });
    assert!(nodes[0].last_lobby().sides_swapped);
    assert_ne!(nodes[0].last_lobby().match_id, before.match_id);
    assert_clean(&nodes);
}

#[test]
fn captains_draft_with_private_elo_over_tcp() {
    let mut elo = PrivateEloStore::in_memory();
    for (name, rating) in [
        ("p1", 1000.0),
        ("p2", 1400.0),
        ("p3", 1300.0),
        ("p4", 900.0),
    ] {
        elo.set_rating(name, rating).unwrap();
    }
    let server = GameServer::bind("127.0.0.1:0", session(TeamSize::TwoVTwo, 0), elo).unwrap();
    let addr = server.local_addr().to_string();
    let mut nodes = join_all(&addr, 4, false);
    nodes[0].send(NetMsg::StartDraft {
        mode: DraftMode::CaptainsDraft,
    });
    pump_until(&mut nodes, "captains", |ns| {
        ns[0].last_lobby().draft.is_some()
    });
    let draft = nodes[0].last_lobby().draft.unwrap();
    assert_eq!(
        draft.captains,
        Some([3, 2]),
        "weaker captain (1300) picks first"
    );
    assert_eq!(draft.pick_order, vec![0, 1]);

    nodes[2].send(NetMsg::Draft(DraftAction::Pick { player_id: 1 }));
    pump_until(&mut nodes, "picks done", |ns| {
        ns[0].last_lobby().draft.unwrap().phase == DraftPhase::MapVeto
    });
    let draft = nodes[0].last_lobby().draft.unwrap();
    assert_eq!(draft.teams, [vec![3, 1], vec![2, 4]]);

    loop {
        let draft = nodes[0].last_lobby().draft.unwrap();
        if draft.phase != DraftPhase::MapVeto {
            break;
        }
        let captain = draft.captains.unwrap()[usize::from(draft.veto_turn)];
        let left = draft.pool.len();
        nodes[usize::from(captain) - 1].send(NetMsg::Draft(DraftAction::Veto {
            map: draft.pool[0].clone(),
        }));
        pump_until(&mut nodes, "strike", |ns| {
            ns[0].last_lobby().draft.unwrap().pool.len() < left
        });
    }
    let draft = nodes[0].last_lobby().draft.unwrap();
    assert_eq!(draft.phase, DraftPhase::Ready);
    assert_eq!(draft.pool.len(), 1);
    let map = draft.map.clone().unwrap();
    for node in nodes.iter_mut() {
        node.send(NetMsg::SetReady { ready: true });
    }
    pump_until(&mut nodes, "match start", |ns| {
        ns.iter().all(|n| n.world.is_some())
    });
    let lobby = nodes[0].last_lobby();
    assert_eq!(lobby.map, Some(map));
    assert_eq!(lobby.seat(1).unwrap().team, 0);
    assert_eq!(lobby.seat(4).unwrap().team, 1);
}

#[test]
fn tactical_pause_needs_half_of_each_team_to_enable_and_disable() {
    let server = GameServer::bind(
        "127.0.0.1:0",
        session(TeamSize::TwoVTwo, 60),
        PrivateEloStore::in_memory(),
    )
    .unwrap();
    let addr = server.local_addr().to_string();
    // Seats 1 and 3 are team 0, seats 2 and 4 team 1.
    let mut nodes = join_all(&addr, 4, false);
    start(&mut nodes);
    wait_ticks(&mut nodes, 8);
    let settle = |nodes: &mut [Node]| {
        for _ in 0..50 {
            for node in nodes.iter_mut() {
                node.pump();
            }
            thread::sleep(Duration::from_millis(2));
        }
    };
    // Seat 1 (the lobby host) alone is half of team 0 but none of team 1: no pause, a tally.
    nodes[0].send(NetMsg::TacticalPause {
        paused: true,
        by: 1,
    });
    pump_until(&mut nodes, "pause tally", |ns| {
        ns.iter().all(|n| {
            n.saw(|m| {
                matches!(m, NetMsg::TacticalPauseVote { target_paused: true, tally }
                    if tally.team0_yes == 1 && tally.team0_needed == 1
                        && tally.team1_yes == 0 && tally.team1_needed == 1)
            })
        })
    });
    settle(&mut nodes);
    assert!(!nodes[0].last_lobby().paused, "the host has no override by default");
    // Seat 2 brings team 1 to half: paused.
    nodes[1].send(NetMsg::TacticalPause {
        paused: true,
        by: 2,
    });
    pump_until(&mut nodes, "paused", |ns| {
        ns.iter().all(|n| n.last_lobby().paused)
    });
    let frozen = server.current_tick();
    thread::sleep(Duration::from_millis(150));
    assert_eq!(server.current_tick(), frozen, "no ticks while paused");
    // Unpausing takes half of each team too: seat 3 (team 0) is not enough.
    nodes[2].send(NetMsg::TacticalPause {
        paused: false,
        by: 3,
    });
    settle(&mut nodes);
    assert!(nodes[0].last_lobby().paused);
    nodes[3].send(NetMsg::TacticalPause {
        paused: false,
        by: 4,
    });
    pump_until(&mut nodes, "unpaused by vote", |ns| {
        ns.iter().all(|n| {
            n.saw(|m| {
                matches!(
                    m,
                    NetMsg::TacticalPause {
                        paused: false,
                        by: 4
                    }
                )
            })
        })
    });
    wait_ticks(&mut nodes, frozen + 16);
    assert_consistent(&nodes, 1);
    assert_clean(&nodes);
}

#[test]
fn match_rules_reach_every_peer_and_telestrator_strokes_reach_teammates_only() {
    let server = GameServer::bind(
        "127.0.0.1:0",
        session(TeamSize::TwoVTwo, 60),
        PrivateEloStore::in_memory(),
    )
    .unwrap();
    let addr = server.local_addr().to_string();
    let mut nodes = join_all(&addr, 4, false);
    let rules = poz2_sim::MatchRules {
        victory_mode: poz2_sim::VictoryMode::Annihilation,
        ..poz2_sim::MatchRules::allied_logistics()
    };
    nodes[0].send(NetMsg::SetMatchRules {
        rules: rules.clone(),
    });
    start(&mut nodes);
    pump_until(&mut nodes, "rules in MatchStart", |ns| {
        ns.iter().all(|n| {
            n.saw(|m| matches!(m, NetMsg::MatchStart { lobby } if lobby.rules == rules))
        })
    });
    // Seat 1 draws; seat 3 (team 0) sees it, seats 2 and 4 (team 1) never do.
    nodes[0].send(NetMsg::TelestratorStroke {
        team: 1, // the server stamps the real team
        color_idx: 2,
        points: vec![(0.0, 0.0), (10.0, 5.0), (20.0, -3.0)],
        from: None,
    });
    pump_until(&mut nodes, "stroke relayed", |ns| {
        ns[2].saw(|m| {
            matches!(m, NetMsg::TelestratorStroke { team: 0, color_idx: 2, points, from: Some(1) }
                if points.len() == 3)
        })
    });
    wait_ticks(&mut nodes, 16);
    for i in [0usize, 1, 3] {
        assert!(
            !nodes[i].saw(|m| matches!(m, NetMsg::TelestratorStroke { .. })),
            "node {i} must not see the stroke"
        );
    }
    assert_clean(&nodes);
}
