//! Milestone 86: stress tests for rejoin and catch-up, secret Team Pick starts, desync
//! reports, and hostile or broken peers.
//!
//! Most of them drive the IO-free [`SessionCore`] through [`Bench`], which plays every client:
//! a tiny deterministic world per connection that applies ticks strictly in order, reports
//! hashes, answers snapshot requests and loads resyncs like the game does. The rest attack
//! real servers over TCP.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::thread;
use std::time::{Duration, Instant};

use poz2_net::{
    AutomatchPlan, ClientMsg, ConnId, DraftAction, DraftMode, DraftPhase, GamePeer, GameServer, HostEvent, LobbySlot,
    MAX_FRAME_BYTES, MAX_PLAYER_TICK_BYTES, MatchLobbyConfig, NetClient, NetHost, NetMessage, NetMsg, Outbound,
    PeerConfig, PeerEvent, PrivateEloStore, ReservedSeat, ResumePoint, ResyncBase, SeatStatus, ServerEvent, ServerMsg,
    ServerSeed, SessionConfig, SessionCore, SessionPhase, SlotController, TeamSize, TickBundle, token_digest,
};
use poz2_sim::SimCommand;
use serde::{Deserialize, Serialize};

const GRACE: u64 = 100;
const WAIT: Duration = Duration::from_secs(20);

fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Stand-in for `SimWorld`: a hash chain over every applied order plus who the AI plays for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Toy {
    tick: u64,
    acc: u64,
    ai: BTreeMap<u8, bool>,
}

impl Toy {
    fn new(seed: u64) -> Self {
        Self { tick: 0, acc: mix(seed), ai: BTreeMap::new() }
    }

    fn apply(&mut self, bundle: &TickBundle) {
        assert_eq!(bundle.tick, self.tick + 1, "ticks arrive in order without gaps");
        self.tick = bundle.tick;
        self.acc = mix(self.acc ^ bundle.tick);
        for (pid, commands) in &bundle.player_commands {
            for command in commands {
                let text = serde_json::to_string(command).unwrap();
                self.acc = text.bytes().fold(mix(self.acc ^ u64::from(*pid)), |h, b| mix(h ^ u64::from(b)));
                if let SimCommand::SetAiTakeover { enabled } = command {
                    self.ai.insert(*pid, *enabled);
                }
            }
        }
    }

    fn hash(&self) -> u64 {
        self.ai.iter().fold(mix(self.acc), |h, (pid, on)| mix(h ^ (u64::from(*pid) << 1) ^ u64::from(*on)))
    }
}

struct Client {
    pid: u8,
    token: u64,
    seed: u64,
    world: Toy,
    log: Vec<NetMsg>,
    /// Hash everything wrong from now on.
    broken: bool,
    /// Refuse every resync.
    stubborn: bool,
}

/// A session core with every client played in memory.
struct Bench {
    core: SessionCore,
    now: u64,
    clients: BTreeMap<ConnId, Client>,
    closed: Vec<ConnId>,
    events: Vec<ServerEvent>,
}

fn cfg(size: TeamSize) -> SessionConfig {
    SessionConfig { team_size: size, tick_hz: 0, grace_ms: GRACE, hash_interval: 4, start_countdown_ms: 0, ..SessionConfig::default() }
}

fn hello(name: &str, token: Option<u64>, resume: Option<ResumePoint>) -> NetMsg {
    NetMsg::Hello {
        name: name.to_string(),
        reconnect_token: token,
        failover_addr: None,
        resume,
        spectator: false,
        client_version: String::new(),
        stats_hash: String::new(),
        pubkey_hex: None,
        room_id: None,
    }
}

impl Bench {
    fn new(core: SessionCore) -> Self {
        Self { core, now: 0, clients: BTreeMap::new(), closed: Vec::new(), events: Vec::new() }
    }

    fn lobby(size: TeamSize) -> Self {
        let mut bench = Self::new(SessionCore::new(cfg(size), PrivateEloStore::in_memory()));
        for conn in 1..=size.seats() as ConnId {
            bench.join(conn, hello(&format!("p{conn}"), None, None));
        }
        bench
    }

    fn started(size: TeamSize) -> Self {
        let mut bench = Self::lobby(size);
        bench.send(1, NetMsg::ForceStart);
        assert_eq!(bench.core.phase(), SessionPhase::InMatch);
        bench
    }

    fn join(&mut self, conn: ConnId, hello: NetMsg) {
        self.core.on_connect(conn, self.now);
        self.clients.insert(
            conn,
            Client { pid: 0, token: 0, seed: 0, world: Toy::new(0), log: Vec::new(), broken: false, stubborn: false },
        );
        self.send(conn, hello);
    }

    fn send(&mut self, conn: ConnId, msg: NetMsg) {
        self.core.on_message(conn, msg, self.now);
        self.pump();
    }

    fn leave(&mut self, conn: ConnId) -> Client {
        let client = self.clients.remove(&conn).expect("client");
        self.core.on_disconnect(conn, self.now);
        self.pump();
        client
    }

    fn wait(&mut self, ms: u64) {
        self.now += ms;
        self.core.update(self.now);
        self.pump();
    }

    /// Every connected seat orders something, then the tick is sealed.
    fn ticks(&mut self, count: u64) {
        for _ in 0..count {
            let tick = self.core.current_tick();
            let conns: Vec<ConnId> = self.clients.keys().copied().collect();
            for conn in conns {
                if tick % 3 == conn % 3 {
                    let commands = vec![SimCommand::Stop { squad_id: (tick * 10 + conn) as u32 }];
                    self.core.on_message(conn, NetMsg::Commands { commands }, self.now);
                }
            }
            self.core.seal_tick().expect("a running match seals");
            self.now += 125;
            self.pump();
        }
    }

    /// Deliver frames until nobody has anything more to say.
    fn pump(&mut self) {
        loop {
            self.events.extend(self.core.drain_events());
            let out = self.core.drain_outbound();
            if out.is_empty() {
                return;
            }
            let mut replies = Vec::new();
            for item in out {
                match item {
                    Outbound::Close(conn) => self.closed.push(conn),
                    Outbound::Send { to, msg } => {
                        for conn in to {
                            if let Some(client) = self.clients.get_mut(&conn) {
                                client.receive(conn, &msg, &mut replies);
                            }
                        }
                    }
                }
            }
            for (conn, msg) in replies {
                self.core.on_message(conn, msg, self.now);
            }
        }
    }

    fn seat(&self, pid: u8) -> (SeatStatus, bool) {
        let lobby = self.core.lobby();
        let seat = lobby.seat(pid).expect("seat");
        (seat.status, seat.ai_takeover)
    }

    fn desyncs(&self) -> Vec<(u64, u8)> {
        self.events
            .iter()
            .filter_map(|e| match e {
                ServerEvent::DesyncDetected { tick, player_id, .. } => Some((*tick, *player_id)),
                _ => None,
            })
            .collect()
    }

    fn assert_all_in_step(&self) {
        let tick = self.core.current_tick();
        let mut hashes: Vec<(u64, u64)> = self.clients.values().map(|c| (c.world.tick, c.world.hash())).collect();
        hashes.dedup();
        assert_eq!(hashes.len(), 1, "every world is identical");
        assert_eq!(hashes[0].0, tick);
        // And identical to a world that never missed anything.
        let mut fresh = Toy::new(self.clients.values().next().unwrap().seed);
        for bundle in self.core.history() {
            fresh.apply(bundle);
        }
        assert_eq!(fresh.hash(), hashes[0].1);
    }

    fn errors(&self, conn: ConnId) -> usize {
        self.clients[&conn].log.iter().filter(|m| matches!(m, NetMsg::Error { .. })).count()
    }

    fn picks_seen(&self, conn: ConnId) -> Option<Vec<(u8, usize)>> {
        self.clients[&conn].log.iter().rev().find_map(|m| match m {
            NetMsg::TeamStartPicks { picks, .. } => Some(picks.clone()),
            _ => None,
        })
    }

    fn team_of(&self, pid: u8) -> u8 {
        self.core.lobby().seat(pid).unwrap().team
    }
}

impl Client {
    fn receive(&mut self, conn: ConnId, msg: &NetMsg, replies: &mut Vec<(ConnId, NetMsg)>) {
        let bytes = serde_json::to_vec(&NetMessage::Session(msg.clone())).unwrap();
        assert!(bytes.len() <= MAX_FRAME_BYTES, "a {} byte frame cannot be sent", bytes.len());
        self.log.push(msg.clone());
        match msg {
            NetMsg::Welcome { player_id, reconnect_token, lobby, .. } => {
                self.pid = player_id.unwrap_or(0);
                self.token = *reconnect_token;
                self.seed = lobby.seed;
            }
            NetMsg::MatchStart { lobby } => {
                self.seed = lobby.seed;
                self.world = Toy::new(lobby.seed);
            }
            NetMsg::Tick(bundle) => {
                self.world.apply(bundle);
                if self.broken {
                    self.world.acc ^= 0xBAD;
                }
                replies.push((conn, NetMsg::StateHash { tick: self.world.tick, hash: self.world.hash() }));
            }
            NetMsg::SnapshotRequest { .. } => replies.push((
                conn,
                NetMsg::SnapshotOffer {
                    tick: self.world.tick,
                    state_hash: self.world.hash(),
                    snapshot_bytes: serde_json::to_vec(&self.world).unwrap(),
                },
            )),
            NetMsg::ResyncSnapshot { tick, state_hash, snapshot_bytes, catch_up, base, .. } => {
                let mut world = match base {
                    ResyncBase::Snapshot => serde_json::from_slice(snapshot_bytes).unwrap(),
                    ResyncBase::KeepWorld => self.world.clone(),
                    ResyncBase::FromStart => Toy::new(self.seed),
                };
                let ok = *base == ResyncBase::FromStart || (world.tick == *tick && world.hash() == *state_hash);
                for bundle in catch_up {
                    world.apply(bundle);
                }
                self.broken = false;
                let ack = NetMsg::ResyncAck {
                    tick: world.tick,
                    state_hash: world.hash(),
                    ok: ok && !self.stubborn,
                };
                self.world = world;
                replies.push((conn, ack));
            }
            _ => {}
        }
    }
}

// ---- 1. Rejoin and late-history catch-up ------------------------------------------------

#[test]
fn a_late_rejoin_replays_everything_and_takes_the_army_back_from_the_ai() {
    for size in [TeamSize::TwoVTwo, TeamSize::FourVFour] {
        for keeps_world in [true, false] {
            let mut bench = Bench::started(size);
            bench.ticks(50);
            let gone = bench.leave(2);
            let pid = gone.pid;
            assert_eq!(bench.seat(pid), (SeatStatus::Disconnected, false));
            bench.wait(GRACE);
            assert_eq!(bench.seat(pid), (SeatStatus::AiTakeover, true));
            for _ in 0..30 {
                let order = vec![SimCommand::Stop { squad_id: 9_999 }];
                bench.send(1, NetMsg::AiCommands { player_id: pid, commands: order });
                bench.ticks(10);
            }
            assert_eq!(bench.clients[&1].world.ai.get(&pid), Some(&true));

            // Back with the old world (a network drop) or with nothing (a restarted game).
            let resume = keeps_world
                .then(|| ResumePoint { tick: gone.world.tick, state_hash: gone.world.hash() });
            bench.core.on_connect(20, bench.now);
            bench.clients.insert(20, Client { log: Vec::new(), ..gone });
            bench.send(20, hello("p2", Some(bench.clients[&20].token), resume));
            assert_eq!(bench.clients[&20].pid, pid, "the same seat");
            assert_eq!(bench.seat(pid), (SeatStatus::Connected, false));
            bench.ticks(1);
            assert_eq!(bench.clients[&20].world.ai.get(&pid), Some(&false), "handed back through the lockstep");
            // The AI driver may no longer order this army; its player may.
            let before = bench.errors(1);
            bench.send(1, NetMsg::AiCommands { player_id: pid, commands: vec![SimCommand::Stop { squad_id: 1 }] });
            assert_eq!(bench.errors(1), before + 1);
            let own = SimCommand::Stop { squad_id: 4_242 };
            bench.send(20, NetMsg::Commands { commands: vec![own.clone()] });
            let bundle = bench.core.seal_tick().unwrap();
            assert!(bundle.player_commands.iter().any(|(p, c)| *p == pid && c.contains(&own)));
            bench.pump();
            bench.ticks(40);
            bench.assert_all_in_step();
            assert_eq!(bench.desyncs(), [], "{size:?}, keeps world: {keeps_world}");
        }
    }
}

#[test]
fn players_dropping_and_rejoining_over_and_over_never_drift() {
    let mut bench = Bench::started(TeamSize::FourVFour);
    let mut conn_of: BTreeMap<u8, ConnId> = (1..=8).map(|pid| (pid, ConnId::from(pid))).collect();
    let mut rng = 7u64;
    let mut next_conn = 100;
    let mut away: BTreeMap<u8, Client> = BTreeMap::new();
    for _ in 0..400 {
        rng = mix(rng);
        let pid = (rng % 8) as u8 + 1;
        if let Some(back) = away.remove(&pid) {
            next_conn += 1;
            let (token, world) = (back.token, back.world.clone());
            let resume = (rng & 0x100 != 0).then(|| ResumePoint { tick: world.tick, state_hash: world.hash() });
            bench.core.on_connect(next_conn, bench.now);
            bench.clients.insert(next_conn, back);
            bench.send(next_conn, hello("back", Some(token), resume));
            conn_of.insert(pid, next_conn);
        } else if away.len() < 6 {
            away.insert(pid, bench.leave(conn_of[&pid]));
        }
        bench.wait(rng >> 60 << 4);
        bench.ticks(rng >> 32 & 7);
    }
    for (pid, back) in away {
        next_conn += 1;
        let token = back.token;
        bench.core.on_connect(next_conn, bench.now);
        bench.clients.insert(next_conn, back);
        bench.send(next_conn, hello("back", Some(token), None));
        assert_eq!(bench.seat(pid), (SeatStatus::Connected, false));
    }
    bench.ticks(20);
    bench.assert_all_in_step();
    assert_eq!(bench.desyncs(), []);
    assert!(bench.closed.is_empty(), "{:?}", bench.closed);
}

#[test]
fn a_catch_up_larger_than_a_frame_arrives_in_parts() {
    let mut bench = Bench::started(TeamSize::OneVOne);
    let gone = bench.leave(2);
    let bulk: Vec<SimCommand> = (0..9_000).map(|squad_id| SimCommand::Stop { squad_id }).collect();
    let size = serde_json::to_vec(&bulk).unwrap().len();
    assert!(size < MAX_PLAYER_TICK_BYTES);
    let ticks = 2 * MAX_FRAME_BYTES / size;
    for _ in 0..ticks {
        bench.core.on_message(1, NetMsg::Commands { commands: bulk.clone() }, bench.now);
        bench.core.seal_tick().unwrap();
        // The other client plays along without the per-frame size check slowing this down.
    }
    let first_out = bench.core.drain_outbound();
    drop(first_out);
    // Nobody can offer a snapshot: the whole match has to be replayed.
    bench.core.on_disconnect(1, bench.now);
    bench.clients.clear();
    bench.pump();
    let (token, seed) = (gone.token, gone.seed);
    bench.core.on_connect(20, bench.now);
    bench.clients.insert(20, Client { world: Toy::new(seed), log: Vec::new(), ..gone });
    bench.send(20, hello("p2", Some(token), None));
    let log = &bench.clients[&20].log;
    assert!(log.iter().any(|m| matches!(m, NetMsg::ResyncSnapshot { catch_up, .. } if !catch_up.is_empty())));
    assert!(log.iter().filter(|m| matches!(m, NetMsg::Tick(_))).count() > 1, "the rest follows as ticks");
    assert_eq!(bench.seat(2).0, SeatStatus::Connected);
    bench.assert_all_in_step();
}

#[test]
fn a_peer_that_cannot_resync_loses_its_seat_to_the_ai_and_may_return() {
    let mut bench = Bench::started(TeamSize::TwoVTwo);
    bench.ticks(8);
    bench.clients.get_mut(&3).unwrap().stubborn = true;
    bench.clients.get_mut(&3).unwrap().broken = true;
    bench.ticks(4);
    assert_eq!(bench.closed, [3], "given up after three tries");
    assert_eq!(bench.seat(3), (SeatStatus::Disconnected, false));
    let mut client = bench.clients.remove(&3).unwrap();
    bench.wait(GRACE);
    assert_eq!(bench.seat(3), (SeatStatus::AiTakeover, true), "the army is not left idle");
    bench.ticks(8);
    client.stubborn = false;
    let token = client.token;
    bench.core.on_connect(30, bench.now);
    bench.clients.insert(30, client);
    bench.send(30, hello("p3", Some(token), None));
    assert_eq!(bench.seat(3), (SeatStatus::Connected, false));
    bench.ticks(8);
    bench.assert_all_in_step();
}

#[test]
fn a_token_rejoin_replaces_a_connection_that_still_looks_alive() {
    let mut bench = Bench::started(TeamSize::TwoVTwo);
    bench.ticks(10);
    let token = bench.clients[&2].token;
    let old = bench.clients.remove(&2).unwrap();
    bench.core.on_connect(20, bench.now);
    bench.clients.insert(20, Client { log: Vec::new(), ..old });
    bench.send(20, hello("p2", Some(token), None));
    assert_eq!(bench.closed, [2]);
    // The late end of the old line changes nothing for the new one.
    bench.core.on_disconnect(2, bench.now);
    bench.ticks(10);
    assert_eq!(bench.seat(2), (SeatStatus::Connected, false));
    bench.assert_all_in_step();
    assert_eq!(bench.desyncs(), []);
}

#[test]
fn a_rematch_opens_the_seats_of_players_who_never_came_back() {
    let mut bench = Bench::started(TeamSize::TwoVTwo);
    bench.ticks(4);
    bench.leave(4);
    bench.wait(GRACE);
    for conn in 1..=3 {
        bench.send(conn, NetMsg::ReportResult { winning_team: 0 });
    }
    assert_eq!(bench.core.phase(), SessionPhase::Finished);
    bench.send(1, NetMsg::RequestRematch { swap_sides: false });
    assert_eq!(bench.seat(4), (SeatStatus::Open, false));
    bench.join(40, hello("newcomer", None, None));
    assert_eq!(bench.clients[&40].pid, 4);
    bench.send(1, NetMsg::ForceStart);
    bench.ticks(8);
    bench.assert_all_in_step();
}

#[test]
fn an_automatch_player_who_drops_before_the_start_gets_the_seat_back() {
    let seat = |name: &str, team, faction: &str| ReservedSeat {
        name: name.into(),
        team,
        faction_code: faction.into(),
        ..Default::default()
    };
    let plan = AutomatchPlan {
        map: "x".into(),
        seats: vec![seat("ann", 0, "british"), seat("bob", 1, "west_german")],
        countdown_ms: 0,
        ..Default::default()
    };
    let core = SessionCore::new(
        SessionConfig { automatch: Some(plan), ..cfg(TeamSize::OneVOne) },
        PrivateEloStore::in_memory(),
    );
    let mut bench = Bench::new(core);
    bench.join(1, hello("ann", None, None));
    bench.leave(1);
    bench.join(2, hello("ann", None, None));
    assert!(bench.closed.is_empty(), "{:?}", bench.closed);
    assert_eq!(bench.core.lobby().seat(1).unwrap().faction_code, "british");
    bench.join(3, hello("bob", None, None));
    assert_eq!(bench.core.phase(), SessionPhase::InMatch);
}

#[test]
fn a_failover_host_trusts_the_ticks_about_who_the_ai_plays_for() {
    let mut bench = Bench::started(TeamSize::TwoVTwo);
    bench.ticks(6);
    let gone = bench.leave(4);
    // The takeover is announced, but the host dies before it reaches a tick.
    bench.wait(GRACE);
    assert!(bench.core.lobby().seat(4).unwrap().ai_takeover);
    let world = bench.clients[&2].world.clone();
    let seed = ServerSeed {
        lobby: bench.core.lobby(),
        seat_digests: bench
            .clients
            .values()
            .map(|c| (c.pid, token_digest(c.token, bench.core.session_id())))
            .chain([(4, token_digest(gone.token, bench.core.session_id()))])
            .collect(),
        tick: world.tick,
        state_hash: world.hash(),
        snapshot_bytes: serde_json::to_vec(&world).unwrap(),
        history: bench.core.history().to_vec(),
    };
    let mut next = Bench::new(SessionCore::from_seed(cfg(TeamSize::TwoVTwo), PrivateEloStore::in_memory(), seed, 0));
    assert!(!next.core.lobby().seat(4).unwrap().ai_takeover);
    for (conn, client) in std::mem::take(&mut bench.clients) {
        let resume = ResumePoint { tick: client.world.tick, state_hash: client.world.hash() };
        let token = client.token;
        next.core.on_connect(conn, 0);
        next.clients.insert(conn, client);
        next.send(conn, hello("p", Some(token), Some(resume)));
    }
    next.wait(GRACE);
    next.ticks(4);
    assert_eq!(next.clients[&1].world.ai.get(&4), Some(&true), "the takeover reaches the worlds");
    next.assert_all_in_step();
}

// ---- 2. Secret Team Pick starts ----------------------------------------------------------

/// No frame up to the match start may show `conn` the other team's picks.
fn assert_no_leak(bench: &Bench) {
    for (conn, client) in &bench.clients {
        // Team changes come as lobby frames, always before the picks they allow.
        let mut team = None;
        for msg in &client.log {
            let lobby = match msg {
                NetMsg::Lobby(lobby) | NetMsg::Welcome { lobby, .. } | NetMsg::Rematch { lobby, .. } => lobby,
                NetMsg::MatchStart { .. } => break,
                NetMsg::TeamStartPicks { team: shown, picks } => {
                    for (pid, _) in picks {
                        assert_eq!(bench.team_of(*pid), *shown, "conn {conn} got a pick filed under the wrong team");
                    }
                    team = Some(*shown);
                    continue;
                }
                _ => continue,
            };
            assert!(lobby.rules.team_start_assignments.is_empty(), "conn {conn} saw picks in a lobby frame");
        }
        if let Some(shown) = team {
            assert_eq!(shown, bench.team_of(client.pid), "conn {conn} last saw the other team's picks");
        }
    }
}

fn team_pick_lobby(size: TeamSize) -> Bench {
    let mut bench = Bench::lobby(size);
    bench.send(1, NetMsg::SetMatchRules { rules: poz2_sim::MatchRules::default().with_team_pick() });
    bench
}

#[test]
fn start_picks_stay_secret_through_leaving_joining_and_faction_changes() {
    let mut bench = team_pick_lobby(TeamSize::TwoVTwo);
    for conn in 1..=4 {
        bench.send(conn, NetMsg::ClaimStartSpot { spot_index: usize::from(conn > 2) });
    }
    assert_no_leak(&bench);
    // Seats 1 and 3 are team 0, 2 and 4 team 1.
    assert_eq!(bench.picks_seen(1), Some(vec![(1, 0), (3, 1)]));
    assert_eq!(bench.picks_seen(2), Some(vec![(2, 0), (4, 1)]));

    bench.send(3, NetMsg::SetLoadout { faction_code: Some("aef".into()), commanders: None, bulletins: None });
    assert_no_leak(&bench);

    // A leaver's pick goes with them, and only their team hears of it.
    let enemy_frames = bench.clients[&2].log.iter().filter(|m| matches!(m, NetMsg::TeamStartPicks { .. })).count();
    bench.leave(3);
    assert_eq!(bench.picks_seen(1), Some(vec![(1, 0)]));
    let after = bench.clients[&2].log.iter().filter(|m| matches!(m, NetMsg::TeamStartPicks { .. })).count();
    assert_eq!(after, enemy_frames, "the enemy cannot even tell that a pick changed");

    // Whoever takes the seat learns the picks of their own team, and gets no inherited one.
    bench.join(30, hello("new", None, None));
    assert_eq!(bench.clients[&30].pid, 3);
    assert_eq!(bench.picks_seen(30), Some(vec![(1, 0)]));
    // The same for a second connection with the seat's token.
    let token = bench.clients[&2].token;
    bench.clients.remove(&2);
    bench.join(20, hello("p2", Some(token), None));
    assert_eq!(bench.picks_seen(20), Some(vec![(2, 0), (4, 1)]));
    // Spectators see none at all.
    bench.core.on_connect(50, bench.now);
    bench.clients.insert(50, Client {
        pid: 0,
        token: 0,
        seed: 0,
        world: Toy::new(0),
        log: Vec::new(),
        broken: false,
        stubborn: false,
    });
    let NetMsg::Hello { name, client_version, .. } = hello("eye", None, None) else { unreachable!() };
    bench.send(50, NetMsg::Hello {
        name,
        reconnect_token: None,
        failover_addr: None,
        resume: None,
        spectator: true,
        client_version,
        stats_hash: String::new(),
        pubkey_hex: None,
        room_id: None,
    });
    bench.send(1, NetMsg::ClaimStartSpot { spot_index: 1 });
    assert_eq!(bench.picks_seen(50), None);
    bench.clients.remove(&50);
    assert_no_leak(&bench);
}

#[test]
fn a_player_swapped_to_the_other_team_takes_no_secret_along() {
    let mut bench = team_pick_lobby(TeamSize::TwoVTwo);
    bench.send(1, NetMsg::StartDraft { mode: DraftMode::RollUntilReady });
    assert_eq!(bench.core.phase(), SessionPhase::Drafting);
    let teams = bench.core.lobby().draft.unwrap().teams;
    for team in &teams {
        for (spot, pid) in team.iter().enumerate() {
            bench.send(ConnId::from(*pid), NetMsg::ClaimStartSpot { spot_index: spot });
        }
    }
    assert_no_leak(&bench);
    for client in bench.clients.values_mut() {
        client.log.clear();
    }
    let (a, b) = (teams[0][0], teams[1][0]);
    bench.send(1, NetMsg::Draft(DraftAction::Swap { a, b }));
    assert_eq!((bench.team_of(a), bench.team_of(b)), (1, 0));
    // Both movers knew their old team's plan, so every pick is void and nobody is told any.
    for conn in 1..=4 {
        assert_eq!(bench.picks_seen(conn), Some(Vec::new()), "conn {conn}");
    }
    assert_no_leak(&bench);
    bench.send(ConnId::from(a), NetMsg::ClaimStartSpot { spot_index: 1 });
    assert_eq!(bench.picks_seen(ConnId::from(teams[1][1])), Some(vec![(a, 1)]), "new team mate");
    assert_eq!(bench.picks_seen(ConnId::from(teams[0][1])), Some(Vec::new()), "old team mate");
    assert_no_leak(&bench);
}

#[test]
fn a_session_never_opens_with_start_picks_in_its_public_rules() {
    let rules = poz2_sim::MatchRules {
        team_start_assignments: vec![(0, 1), (1, 0)],
        ..poz2_sim::MatchRules::default().with_team_pick()
    };
    let core = SessionCore::new(SessionConfig { rules, ..cfg(TeamSize::TwoVTwo) }, PrivateEloStore::in_memory());
    assert!(core.lobby().rules.is_team_pick());
    assert!(core.lobby().rules.team_start_assignments.is_empty());
}

fn lan_lobby(seats: u8) -> MatchLobbyConfig {
    MatchLobbyConfig {
        match_id: 86,
        map_path: "data/maps/4p_semois".into(),
        seed: 86,
        slots: (1..=seats)
            .map(|player_id| LobbySlot {
                player_id,
                team: (player_id - 1) % 2,
                faction_code: if player_id % 2 == 1 { "soviet" } else { "german" }.into(),
                controller: SlotController::Empty,
                ready: false,
                ai_level: 10,
                client_version: String::new(),
                ai_persona: String::new(),
                commanders: Vec::new(),
                bulletins: Vec::new(),
            })
            .collect(),
        started: false,
        rules: poz2_sim::MatchRules::default(),
        host_release: None, active_mods: Vec::new(), mod_set_hash: String::new(), stats_hash: String::new(),
        start_picks: Vec::new(), map_sides_randomized: false, swap_map_sides: false, launch_countdown_ms: None, tuning_mods: Default::default(),
    }
}

fn wait_msg(client: &NetClient, buf: &mut Vec<ServerMsg>, pred: impl Fn(&ServerMsg) -> bool) -> ServerMsg {
    let start = Instant::now();
    loop {
        if let Some(at) = buf.iter().position(&pred) {
            return buf.remove(at);
        }
        assert!(start.elapsed() < WAIT, "timed out; have {buf:?}");
        thread::sleep(Duration::from_millis(2));
        buf.extend(client.poll_messages());
    }
}

#[test]
fn a_lan_host_shows_each_client_only_its_own_teams_starts_until_the_match() {
    let host = NetHost::bind("127.0.0.1:0", lan_lobby(4)).unwrap();
    let addr = host.local_addr().unwrap().to_string();
    let mut clients: Vec<(NetClient, Vec<ServerMsg>)> = Vec::new();
    for n in 1..=4 {
        let client = NetClient::connect(&addr, &format!("p{n}"), None).unwrap();
        let mut buf = Vec::new();
        wait_msg(&client, &mut buf, |m| matches!(m, ServerMsg::Welcome { assigned_player_id, .. } if *assigned_player_id == n));
        clients.push((client, buf));
    }
    let all = vec![(0, 1), (1, 0), (2, 0), (3, 1)];
    let rules = poz2_sim::MatchRules {
        team_start_assignments: all.clone(),
        ..poz2_sim::MatchRules::default().with_team_pick()
    };
    host.set_rules(rules);
    // A joiner's change makes the host send the lobby once more.
    clients[0].0.send(ClientMsg::UpdateSlot { player_id: 1, faction_code: Some("aef".into()), team: None, ready: Some(true) }).unwrap();
    for (index, (client, buf)) in clients.iter_mut().enumerate() {
        let team = index % 2;
        let own: Vec<_> = all.iter().copied().filter(|(sim, _)| usize::from(*sim) % 2 == team).collect();
        let msg = wait_msg(client, buf, |m| {
            matches!(m, ServerMsg::LobbyUpdated { lobby } if lobby.rules.is_team_pick() && lobby.slots[0].ready)
        });
        let ServerMsg::LobbyUpdated { lobby } = msg else { unreachable!() };
        assert_eq!(lobby.rules.team_start_assignments, own, "client {index}");
        if team == 0 {
            assert_eq!(lobby.slots[0].faction_code, "aef", "teammate sees own team's faction");
        } else {
            assert_eq!(lobby.slots[0].faction_code, "", "enemy human faction stays scrubbed on the wire");
        }
        for msg in buf.iter() {
            if let ServerMsg::LobbyUpdated { lobby } = msg {
                assert!(lobby.rules.team_start_assignments.iter().all(|entry| own.contains(entry)));
                if team != 0 {
                    assert!(lobby.slots[0].faction_code.is_empty());
                }
            }
        }
    }
    host.start_match().unwrap();
    for (client, buf) in &mut clients {
        let msg = wait_msg(client, buf, |m| matches!(m, ServerMsg::MatchStarted { .. }));
        let ServerMsg::MatchStarted { lobby } = msg else { unreachable!() };
        assert_eq!(lobby.rules.team_start_assignments, all, "every world needs all of them");
        assert_eq!(lobby.slots[0].faction_code, "aef", "match start reveals every seat's faction");
    }
}

// ---- 3. Desync reports -------------------------------------------------------------------

#[test]
fn every_diverging_player_is_reported_at_its_own_first_bad_tick() {
    let mut core = SessionCore::new(cfg(TeamSize::FourVFour), PrivateEloStore::in_memory());
    for conn in 1..=8 {
        core.on_connect(conn, 0);
        core.on_message(conn, hello(&format!("p{conn}"), None, None), 0);
    }
    core.on_message(1, NetMsg::ForceStart, 0);
    for _ in 0..12 {
        core.seal_tick();
    }
    core.drain_events();
    // Seats 3 and 6 are both wrong at tick 4 already; seat 5 only from tick 8 on. Everybody
    // but seat 8 has reported all three rounds before the first one can settle.
    let hash = |conn: ConnId, tick: u64| match (conn, tick) {
        (3 | 6, _) => 900 + conn,
        (5, 8..) => 905,
        _ => tick,
    };
    for conn in 1..=7 {
        for tick in [4, 8, 12] {
            core.on_message(conn, NetMsg::StateHash { tick, hash: hash(conn, tick) }, 1);
        }
    }
    assert!(core.drain_events().is_empty());
    core.drain_outbound();
    for tick in [4, 8, 12] {
        core.on_message(8, NetMsg::StateHash { tick, hash: tick }, 2);
    }
    let events = core.drain_events();
    let found: Vec<(u64, u8, u64, u64)> = events
        .iter()
        .filter_map(|e| match e {
            ServerEvent::DesyncDetected { tick, player_id, expected, got } => Some((*tick, *player_id, *expected, *got)),
            _ => None,
        })
        .collect();
    assert_eq!(found, [(4, 3, 4, 903), (4, 6, 4, 906), (8, 5, 8, 905)]);
    let log: Vec<&String> = events
        .iter()
        .filter_map(|e| match e {
            ServerEvent::Log(line) if line.starts_with("desync") => Some(line),
            _ => None,
        })
        .collect();
    assert!(log[2].contains("player 5 (p5) at tick 8") && log[2].contains("last agreed tick before it: 4"), "{}", log[2]);
    // The rest plays on, and no diverged peer is asked for the healthy world.
    for conn in [1, 2, 4, 7, 8] {
        assert_eq!(core.lobby().seat(conn as u8).unwrap().status, SeatStatus::Connected);
    }
    let asked: Vec<ConnId> = core
        .drain_outbound()
        .into_iter()
        .filter_map(|o| match o {
            Outbound::Send { to, msg: NetMsg::SnapshotRequest { .. } } => Some(to),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(asked, [1]);
    assert_eq!([4, 8, 12].map(|t| core.verified_hash(t)), [Some(4), Some(8), Some(12)]);
}

#[test]
fn a_desynced_player_is_healed_without_touching_the_others() {
    let mut bench = Bench::started(TeamSize::FourVFour);
    bench.ticks(9);
    bench.clients.get_mut(&5).unwrap().broken = true;
    bench.ticks(20);
    assert_eq!(bench.desyncs(), [(12, 5)], "first compared tick after 9");
    bench.assert_all_in_step();
    for (conn, client) in &bench.clients {
        let resyncs = client.log.iter().filter(|m| matches!(m, NetMsg::ResyncSnapshot { .. })).count();
        assert_eq!(resyncs, usize::from(*conn == 5), "conn {conn}");
    }
    assert!(bench.closed.is_empty(), "{:?}", bench.closed);
}

#[test]
fn one_peer_cannot_fix_the_agreed_hash_alone() {
    let mut core = SessionCore::new(cfg(TeamSize::TwoVTwo), PrivateEloStore::in_memory());
    for conn in 1..=4 {
        core.on_connect(conn, 0);
        core.on_message(conn, hello(&format!("p{conn}"), None, None), 0);
    }
    core.on_message(1, NetMsg::ForceStart, 0);
    for _ in 0..40 {
        core.seal_tick();
    }
    core.drain_events();
    // Ticks nobody compares, a tick that does not exist yet, and tick 0.
    for tick in [0, 1, 7, 44, u64::MAX] {
        core.on_message(3, NetMsg::StateHash { tick, hash: 666 }, 1);
    }
    core.on_message(3, NetMsg::StateHash { tick: 4, hash: 666 }, 1);
    core.update(10);
    for tick in [0, 1, 4, 7, 44, u64::MAX] {
        assert_eq!(core.verified_hash(tick), None, "tick {tick}");
    }
    for conn in [1, 2, 4] {
        core.on_message(conn, NetMsg::StateHash { tick: 4, hash: 4 }, 11);
    }
    assert_eq!(core.verified_hash(4), Some(4));
    let desyncs: Vec<u8> = core
        .drain_events()
        .into_iter()
        .filter_map(|e| match e {
            ServerEvent::DesyncDetected { player_id, .. } => Some(player_id),
            _ => None,
        })
        .collect();
    assert_eq!(desyncs, [3]);
}

// ---- 4. Hostile and broken peers ---------------------------------------------------------

#[test]
fn a_captains_draft_of_two_has_nobody_to_pick_and_does_not_panic() {
    let mut bench = Bench::lobby(TeamSize::OneVOne);
    bench.send(1, NetMsg::StartDraft { mode: DraftMode::CaptainsDraft });
    for conn in [1, 2] {
        for player_id in [0, 1, 2, 255] {
            bench.send(conn, NetMsg::Draft(DraftAction::Pick { player_id }));
        }
    }
    let draft = bench.core.lobby().draft.expect("the draft goes on");
    assert_eq!(draft.phase, DraftPhase::MapVeto);
    // It can be finished: strike maps in turn, then ready up.
    while let Some(draft) = bench.core.lobby().draft.filter(|d| d.phase == DraftPhase::MapVeto) {
        let captain = draft.captains.unwrap()[usize::from(draft.veto_turn)];
        bench.send(ConnId::from(captain), NetMsg::Draft(DraftAction::Veto { map: draft.pool[0].clone() }));
    }
    bench.send(1, NetMsg::SetReady { ready: true });
    bench.send(2, NetMsg::SetReady { ready: true });
    assert_eq!(bench.core.phase(), SessionPhase::InMatch);
}

#[test]
fn orders_without_a_json_form_or_beyond_the_budget_never_reach_a_tick() {
    let mut bench = Bench::started(TeamSize::TwoVTwo);
    // What a hostile client can put on the wire: 1e300 is an infinite f32.
    let text = serde_json::to_string(&NetMsg::Commands {
        commands: vec![SimCommand::Move {
            squad_id: 1,
            x: 77.0,
            z: 0.0,
            facing: None,
        }],
    })
    .unwrap()
    .replace("77.0", "1e300");
    let msg: NetMsg = serde_json::from_str(&text).expect("it parses");
    bench.send(2, msg);
    assert_eq!(bench.errors(2), 1);
    let bulk: Vec<SimCommand> = (0..9_000).map(|squad_id| SimCommand::Stop { squad_id }).collect();
    for _ in 0..200 {
        bench.core.on_message(2, NetMsg::Commands { commands: bulk.clone() }, bench.now);
    }
    let bundle = bench.core.seal_tick().unwrap();
    assert_eq!(bundle.player_commands.len(), 1);
    assert_eq!(bundle.player_commands[0].1.len(), 9_000, "one tick's budget, the rest refused");
    bench.pump();
    bench.ticks(8);
    bench.assert_all_in_step();
}

#[test]
fn a_storm_of_valid_but_senseless_messages_never_stops_the_others() {
    let mut bench = Bench::started(TeamSize::TwoVTwo);
    let mut rng = 1u64;
    for round in 0..3_000u64 {
        rng = mix(rng);
        let tick = [0, 1, bench.core.current_tick(), u64::MAX, rng][(rng >> 8) as usize % 5];
        let msg = match rng % 18 {
            0 => NetMsg::StateHash { tick, hash: rng },
            1 => NetMsg::SnapshotOffer { tick, state_hash: rng, snapshot_bytes: vec![1, 2, 3] },
            2 => NetMsg::ResyncAck { tick, state_hash: rng, ok: rng & 64 != 0 },
            3 => NetMsg::Draft(DraftAction::Pick { player_id: rng as u8 }),
            4 => NetMsg::ClaimStartSpot { spot_index: rng as usize },
            5 => NetMsg::AiCommands { player_id: rng as u8, commands: vec![SimCommand::Stop { squad_id: 1 }] },
            6 => NetMsg::TelestratorStroke {
                team: 9,
                color_idx: 200,
                points: vec![(f32::INFINITY, 0.0), (1.0, f32::NAN), (1.0, 2.0)],
                from: Some(1),
            },
            7 => NetMsg::ReportResult { winning_team: rng as u8 },
            8 => NetMsg::RequestRematch { swap_sides: true },
            9 => NetMsg::ForceStart,
            10 => NetMsg::StartDraft { mode: DraftMode::CaptainsDraft },
            11 => hello("again", Some(rng), None),
            12 => NetMsg::Tick(TickBundle { tick, player_commands: Vec::new(), host_state_hash: None }),
            13 => NetMsg::MatchFinished { winning_team: 1 },
            14 => NetMsg::SetLoadout {
                faction_code: Some("x".repeat(5_000)),
                commanders: Some(vec!["y".repeat(5_000); 500]),
                bulletins: None,
            },
            15 => NetMsg::Lobby(bench.core.lobby()),
            16 => NetMsg::Chat { text: "z".repeat(5_000), team_only: false },
            _ => NetMsg::Ping { seq: rng as u32 },
        };
        bench.core.on_message(2, msg, bench.now);
        if round % 10 == 0 {
            bench.ticks(1);
        }
        bench.wait(1);
    }
    assert_eq!(bench.core.phase(), SessionPhase::InMatch);
    assert_eq!(bench.core.current_tick(), 300);
    for conn in [1, 3, 4] {
        assert_eq!(bench.clients[&conn].world.tick, 300);
        assert_eq!(bench.seat(conn as u8).0, SeatStatus::Connected);
    }
}

#[test]
fn a_peer_that_goes_silent_is_replaced_by_the_ai() {
    let mut core = SessionCore::new(
        SessionConfig { silence_ms: 1_000, ..cfg(TeamSize::TwoVTwo) },
        PrivateEloStore::in_memory(),
    );
    for conn in 1..=4 {
        core.on_connect(conn, 0);
        core.on_message(conn, hello(&format!("p{conn}"), None, None), 0);
    }
    core.on_message(1, NetMsg::ForceStart, 0);
    for conn in 1..=3 {
        core.on_message(conn, NetMsg::Ping { seq: 1 }, 10);
    }
    let mut now = 10;
    while now < 1_500 {
        now += 100;
        for conn in [1, 3] {
            core.on_message(conn, NetMsg::Ping { seq: 2 }, now);
        }
        core.update(now);
    }
    let lobby = core.lobby();
    assert_eq!(lobby.seat(2).unwrap().status, SeatStatus::AiTakeover);
    assert!(core.drain_outbound().contains(&Outbound::Close(2)));
    assert_eq!(lobby.seat(1).unwrap().status, SeatStatus::Connected);
    assert_eq!(lobby.seat(4).unwrap().status, SeatStatus::Connected, "still loading: it never pinged");
    // A host that slept itself blames nobody.
    core.update(now + 60_000);
    assert_eq!(core.lobby().seat(1).unwrap().status, SeatStatus::Connected);
}

/// A machine that loses its power says no goodbye, and outside a match nothing is written that
/// would show that the line is dead.
#[test]
fn whoever_goes_silent_outside_a_match_loses_their_place() {
    const IDLE: u64 = 3_000;
    /// Lets `ms` pass while only `alive` pings, and returns who was hung up on.
    fn quiet_for(core: &mut SessionCore, now: &mut u64, ms: u64, alive: &[ConnId]) -> Vec<ConnId> {
        let until = *now + ms;
        while *now < until {
            *now += 100;
            alive.iter().for_each(|conn| core.on_message(*conn, NetMsg::Ping { seq: 2 }, *now));
            core.update(*now);
        }
        let closed = core.drain_outbound().into_iter().filter_map(|out| match out {
            Outbound::Close(conn) => Some(conn),
            Outbound::Send { .. } => None,
        });
        closed.collect()
    }
    let watch = |name: &str| {
        let mut msg = hello(name, None, None);
        if let NetMsg::Hello { spectator, .. } = &mut msg {
            *spectator = true;
        }
        msg
    };
    let silence = SessionConfig { silence_ms: 1_000, idle_silence_ms: IDLE, ..cfg(TeamSize::TwoVTwo) };
    let mut core = SessionCore::new(silence.clone(), PrivateEloStore::in_memory());
    let mut now = 0;
    for conn in 1..=6 {
        core.on_connect(conn, now);
        core.on_message(conn, if conn < 5 { hello(&format!("p{conn}"), None, None) } else { watch("eye") }, now);
    }

    // One who is refused is gone at once, and not heard of again.
    core.on_connect(7, now);
    core.on_message(7, hello("p7", None, None), now);
    assert_eq!(quiet_for(&mut core, &mut now, 100, &[1, 2, 3, 4, 5, 6]), [7]);

    // The lobby: a player and a spectator go. The limit of a match is not that of a lobby.
    assert!(quiet_for(&mut core, &mut now, IDLE - 500, &[1, 2, 3, 5]).is_empty());
    assert_eq!(quiet_for(&mut core, &mut now, 1_000, &[1, 2, 3, 5]), [4, 6]);
    assert_eq!((core.lobby().occupied().count(), core.lobby().spectators.len()), (3, 1));

    // A match that is paused: nobody plays, and still nobody is there for ever.
    core.on_message(1, NetMsg::ForceStart, now);
    assert_eq!(core.phase(), SessionPhase::InMatch);
    assert!(quiet_for(&mut core, &mut now, 200, &[1, 2, 3, 5]).is_empty());
    for conn in 1..=3 {
        core.on_message(conn, NetMsg::TacticalPause { paused: true, by: 0 }, now);
    }
    assert!(!core.pause_vote().0, "a vote now would end the pause");
    assert!(quiet_for(&mut core, &mut now, IDLE - 500, &[1, 2, 5]).is_empty());
    assert_eq!(quiet_for(&mut core, &mut now, 1_000, &[1, 2, 5]), [3]);

    // The result screen, down to the last one.
    for conn in 1..=2 {
        core.on_message(conn, NetMsg::ReportResult { winning_team: 0 }, now);
    }
    assert_eq!(core.phase(), SessionPhase::Finished);
    assert_eq!(quiet_for(&mut core, &mut now, IDLE + 500, &[2]), [1, 5]);
    // A host that slept itself blames nobody.
    core.update(now + 60_000);
    now += 60_000;
    assert_eq!(quiet_for(&mut core, &mut now, IDLE + 500, &[]), [2]);
    assert_eq!(core.lobby().spectators.len(), 0);

    // `0` waits for ever.
    let mut patient = SessionCore::new(SessionConfig { idle_silence_ms: 0, ..silence }, PrivateEloStore::in_memory());
    patient.on_connect(1, 0);
    patient.on_message(1, hello("p1", None, None), 0);
    assert!(quiet_for(&mut patient, &mut 0, 10 * IDLE, &[]).is_empty());
}

fn frame(payload: &[u8]) -> Vec<u8> {
    let mut out = (payload.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(payload);
    out
}

/// Bytes a broken or hostile client may send instead of a hello.
fn garbage() -> Vec<Vec<u8>> {
    let hello = frame(&serde_json::to_vec(&NetMessage::Session(hello("x", None, None))).unwrap());
    vec![
        Vec::new(),
        vec![0, 0],
        u32::MAX.to_be_bytes().to_vec(),
        (MAX_FRAME_BYTES as u32).to_be_bytes().to_vec(),
        frame(b""),
        frame(b"{"),
        frame(b"null"),
        frame(&[0xFF; 64]),
        frame("[".repeat(50_000).as_bytes()),
        frame(br#"{"Session":{"NoSuchMessage":{}}}"#),
        frame(br#"{"Client":{"Ping":{"seq":1}}}"#),
        hello[..hello.len() - 1].to_vec(),
    ]
}

fn next_events(peer: &mut GamePeer, until: impl Fn(&PeerEvent) -> bool) -> Vec<PeerEvent> {
    let start = Instant::now();
    let mut seen = Vec::new();
    while !seen.iter().any(&until) {
        assert!(start.elapsed() < WAIT, "timed out; have {seen:?}");
        thread::sleep(Duration::from_millis(1));
        seen.extend(peer.poll());
    }
    seen
}

#[test]
fn a_session_server_keeps_ticking_through_garbage_and_dropped_lines() {
    let server = GameServer::bind(
        "127.0.0.1:0",
        SessionConfig { team_size: TeamSize::OneVOne, tick_hz: 50, start_countdown_ms: 0, ..SessionConfig::default() },
        PrivateEloStore::in_memory(),
    )
    .unwrap();
    let addr = server.local_addr().to_string();
    let mut peers: Vec<GamePeer> = ["ann", "bob"]
        .iter()
        .map(|name| {
            let mut peer = GamePeer::connect(&addr, PeerConfig { name: name.to_string(), ..PeerConfig::default() }).unwrap();
            next_events(&mut peer, |e| matches!(e, PeerEvent::Net(NetMsg::Welcome { .. })));
            peer
        })
        .collect();
    peers[0].send(NetMsg::ForceStart).unwrap();
    next_events(&mut peers[0], |e| matches!(e, PeerEvent::Net(NetMsg::MatchStart { .. })));

    let mut held = Vec::new();
    for bytes in garbage() {
        let mut sock = TcpStream::connect(&addr).unwrap();
        let _ = sock.write_all(&bytes);
        held.push(sock);
    }
    // Half of them hang up mid-frame, the rest just stay there.
    held.truncate(6);
    // A seated player sends rubbish: only that player is dropped.
    drop(peers.pop());
    let from = server.current_tick();
    let want = from + 25;
    let events = next_events(&mut peers[0], |e| matches!(e, PeerEvent::Net(NetMsg::Tick(b)) if b.tick >= want));
    let ticks: Vec<u64> = events
        .iter()
        .filter_map(|e| match e {
            PeerEvent::Net(NetMsg::Tick(b)) => Some(b.tick),
            _ => None,
        })
        .collect();
    assert!(ticks.windows(2).all(|w| w[1] == w[0] + 1), "no gaps: {ticks:?}");
    assert_eq!(server.phase(), SessionPhase::InMatch);
    assert_eq!(server.lobby().seat(1).unwrap().status, SeatStatus::Connected);
    let start = Instant::now();
    drop(server);
    assert!(start.elapsed() < Duration::from_secs(5), "closing is not held up by hanging lines");
}

#[test]
fn a_lan_host_survives_garbage_and_a_client_that_never_reads() {
    let host = NetHost::bind("127.0.0.1:0", lan_lobby(3)).unwrap();
    let addr = host.local_addr().unwrap().to_string();
    for bytes in garbage() {
        let mut sock = TcpStream::connect(&addr).unwrap();
        let _ = sock.write_all(&bytes);
    }
    let good = NetClient::connect(&addr, "good", None).unwrap();
    let mut buf = Vec::new();
    wait_msg(&good, &mut buf, |m| matches!(m, ServerMsg::Welcome { .. }));
    // The second client says hello and then never reads its socket again.
    let mut stuck = TcpStream::connect(&addr).unwrap();
    let hello = NetMessage::Client(ClientMsg::Hello {
        player_name: "stuck".into(),
        rejoin_token: None,
        preferred_slot: None,
        client_version: poz2_version::wire_version(),
        stats_hash: String::new(),
        active_mods: Vec::new(),
        mod_set_hash: String::new(),
    });
    stuck.write_all(&frame(&serde_json::to_vec(&hello).unwrap())).unwrap();
    wait_msg(&good, &mut buf, |m| matches!(m, ServerMsg::PlayerStatus { player_id: 2, .. }));
    host.start_match().unwrap();
    wait_msg(&good, &mut buf, |m| matches!(m, ServerMsg::MatchStarted { .. }));

    let bulk: Vec<SimCommand> = (0..9_000).map(|squad_id| SimCommand::Stop { squad_id }).collect();
    let mut slowest = Duration::ZERO;
    let mut got = Vec::new();
    for tick in 0..60 {
        host.submit_local_commands(0, bulk.clone());
        let start = Instant::now();
        host.seal_and_broadcast_tick(tick, Some(tick));
        slowest = slowest.max(start.elapsed());
        got.extend(good.poll_messages());
    }
    assert!(slowest < Duration::from_secs(1), "a stuck client held up a tick for {slowest:?}");
    let start = Instant::now();
    while !got.iter().any(|m| matches!(m, ServerMsg::TickAdvance(b) if b.tick == 59)) {
        assert!(start.elapsed() < WAIT, "the good client starved");
        thread::sleep(Duration::from_millis(2));
        got.extend(good.poll_messages());
    }
    let start = Instant::now();
    drop(host);
    assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
}

#[test]
fn lan_rejoin_tokens_cannot_be_guessed_and_the_whole_history_comes_back_in_order() {
    let host = NetHost::bind("127.0.0.1:0", lan_lobby(2)).unwrap();
    let addr = host.local_addr().unwrap().to_string();
    let token_of = |name: &str| {
        let client = NetClient::connect(&addr, name, None).unwrap();
        let mut buf = Vec::new();
        match wait_msg(&client, &mut buf, |m| matches!(m, ServerMsg::Welcome { .. })) {
            ServerMsg::Welcome { rejoin_token, .. } => (client, rejoin_token),
            other => panic!("{other:?}"),
        }
    };
    let (ann, _) = token_of("ann");
    let (bob, token) = token_of("bob");
    // The same seat on another host gets another token.
    let other = NetHost::bind("127.0.0.1:0", lan_lobby(2)).unwrap();
    let twin = NetClient::connect(&other.local_addr().unwrap().to_string(), "x", None).unwrap();
    let ServerMsg::Welcome { rejoin_token: twin_token, .. } =
        wait_msg(&twin, &mut Vec::new(), |m| matches!(m, ServerMsg::Welcome { .. }))
    else {
        unreachable!()
    };
    assert!(twin_token.starts_with("p1-") && token.starts_with("p2-"));
    assert_ne!(twin_token[3..], token[3..]);

    host.start_match().unwrap();
    drop(bob);
    let start = Instant::now();
    while !host.poll_events().iter().any(|e| matches!(e, HostEvent::PlayerDisconnected { .. })) {
        assert!(start.elapsed() < WAIT);
        thread::sleep(Duration::from_millis(2));
    }
    // More history than one catch-up frame takes.
    let bulk: Vec<SimCommand> = (0..9_000).map(|squad_id| SimCommand::Stop { squad_id }).collect();
    let sealed = 70;
    for tick in 0..sealed {
        host.submit_local_commands(0, bulk.clone());
        host.seal_and_broadcast_tick(tick, Some(tick * 7));
    }
    let back = NetClient::connect(&addr, "bob", Some(token)).unwrap();
    // The host plays on while the catch-up is under way.
    host.seal_and_broadcast_tick(sealed, Some(1));
    let mut ticks: Vec<u64> = Vec::new();
    let start = Instant::now();
    while ticks.last() != Some(&sealed) {
        assert!(start.elapsed() < WAIT, "got {ticks:?}");
        thread::sleep(Duration::from_millis(2));
        for msg in back.poll_messages() {
            match msg {
                ServerMsg::RejoinCatchup { history, expected_state_hash, .. } => {
                    assert!(ticks.is_empty());
                    assert_eq!(expected_state_hash, history.last().and_then(|b| b.host_state_hash));
                    ticks.extend(history.iter().map(|b| b.tick));
                    assert!(!ticks.is_empty());
                }
                ServerMsg::TickAdvance(bundle) => ticks.push(bundle.tick),
                _ => {}
            }
        }
    }
    assert_eq!(ticks, (0..=sealed).collect::<Vec<_>>());
    drop(ann);
}

#[test]
fn a_stranger_who_announces_a_huge_frame_is_cut_off_at_once() {
    let server =
        GameServer::bind("127.0.0.1:0", SessionConfig::default(), PrivateEloStore::in_memory()).unwrap();
    let mut sock = TcpStream::connect(server.local_addr()).unwrap();
    sock.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    sock.write_all(&(1024u32 * 1024).to_be_bytes()).unwrap();
    let mut byte = [0u8; 1];
    let ended = match sock.read(&mut byte) {
        Ok(n) => n == 0,
        Err(err) => err.kind() == std::io::ErrorKind::ConnectionReset,
    };
    assert!(ended, "the server waits for a megabyte from a peer it does not know");
}
