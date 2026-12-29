//! Spectators of a dedicated server run behind the match: nobody may learn from them what the
//! enemy is doing now. The relay tests drive [`SessionCore`] by hand, so "never" is checked
//! after every single step; the last ones run the real simulation over real sockets.

use std::collections::BTreeMap;
use std::thread;
use std::time::{Duration, Instant};

use poz2_map::{CoverGrid, Heightfield, MapPoint, ScenarioInfo, ScenarioMap};
use poz2_net::{
    ConnId, GamePeer, GameServer, NetMsg, Outbound, PeerConfig, PeerEvent, PrivateEloStore, SPECTATOR_DELAY_TICKS,
    SeatStatus, ServerSeed, SessionConfig, SessionCore, SessionLobby, SessionPhase, TeamSize,
};
use poz2_sim::{ArmyStatsDb, Faction, MatchSetup, SimCommand, SimWorld, SquadRole};

const DELAY: u64 = 20;
const ANN: ConnId = 1;
const BOB: ConnId = 2;
const EYE: ConnId = 50;
const LATE: ConnId = 51;

/// A 1v1 session and everything it has sent to each connection.
struct Relay {
    core: SessionCore,
    inbox: BTreeMap<ConnId, Vec<NetMsg>>,
    now: u64,
}

fn config(delay: u64) -> SessionConfig {
    SessionConfig { team_size: TeamSize::OneVOne, tick_hz: 0, spectator_delay_ticks: delay, start_countdown_ms: 0, ..SessionConfig::default() }
}

impl Relay {
    fn new(cfg: SessionConfig) -> Self {
        Self { core: SessionCore::new(cfg, PrivateEloStore::in_memory()), inbox: BTreeMap::new(), now: 0 }
    }

    fn collect(&mut self) {
        for out in self.core.drain_outbound() {
            if let Outbound::Send { to, msg } = out {
                for conn in to {
                    self.inbox.entry(conn).or_default().push(msg.clone());
                }
            }
        }
    }

    fn send(&mut self, conn: ConnId, msg: NetMsg) {
        self.core.on_message(conn, msg, self.now);
        self.collect();
    }

    fn join(&mut self, conn: ConnId, name: &str, spectator: bool) {
        self.join_on(conn, name, spectator, &poz2_version::wire_version());
    }

    fn join_on(&mut self, conn: ConnId, name: &str, spectator: bool, client_version: &str) {
        self.core.on_connect(conn, self.now);
        self.send(conn, NetMsg::Hello {
            name: name.into(),
            reconnect_token: None,
            failover_addr: None,
            resume: None,
            spectator,
            client_version: client_version.into(),
            stats_hash: String::new(),
            pubkey_hex: None,
            room_id: None,
        });
    }

    fn start(&mut self) {
        self.send(ANN, NetMsg::SetReady { ready: true });
        self.send(BOB, NetMsg::SetReady { ready: true });
        if self.core.phase() == SessionPhase::Lobby {
            self.send(ANN, NetMsg::ForceStart);
        }
        assert_eq!(self.core.phase(), SessionPhase::InMatch);
    }

    /// Both order something, then the tick is sealed.
    fn tick(&mut self) {
        let next = self.core.current_tick() as u32 + 1;
        self.send(ANN, NetMsg::Commands { commands: vec![SimCommand::Stop { squad_id: next }] });
        self.send(BOB, NetMsg::Commands { commands: vec![SimCommand::Retreat { squad_id: 1000 + next }] });
        self.core.seal_tick().expect("a running match");
        self.collect();
    }

    fn got(&self, conn: ConnId) -> &[NetMsg] {
        self.inbox.get(&conn).map_or(&[], Vec::as_slice)
    }

    fn ticks(&self, conn: ConnId) -> Vec<u64> {
        self.got(conn).iter().filter_map(|m| if let NetMsg::Tick(b) = m { Some(b.tick) } else { None }).collect()
    }

    fn has(&self, conn: ConnId, pred: impl Fn(&NetMsg) -> bool) -> bool {
        self.got(conn).iter().any(pred)
    }
}

fn is_start(msg: &NetMsg) -> bool {
    matches!(msg, NetMsg::MatchStart { .. })
}

/// Nothing a spectator was sent says anything about the match later than `horizon`.
fn assert_nothing_newer(relay: &Relay, conn: ConnId, horizon: Option<u64>) {
    for msg in relay.got(conn) {
        match msg {
            NetMsg::Tick(bundle) => {
                assert!(horizon.is_some_and(|h| bundle.tick <= h), "tick {} past {horizon:?}", bundle.tick);
            }
            NetMsg::MatchStart { .. } => assert!(horizon.is_some(), "told of the start too early"),
            NetMsg::Lobby(lobby) | NetMsg::Welcome { lobby, .. } => {
                assert!(horizon.is_some() || lobby.phase != SessionPhase::InMatch, "a lobby from the running match");
            }
            NetMsg::ResyncSnapshot { .. } | NetMsg::SnapshotRequest { .. } => panic!("live state for a spectator"),
            _ => {}
        }
    }
}

#[test]
fn a_spectator_never_gets_a_tick_before_the_match_is_the_delay_past_it() {
    let mut relay = Relay::new(config(DELAY));
    relay.join(ANN, "Ann", false);
    relay.join(BOB, "Bob", false);
    relay.join(EYE, "Eye", true);
    relay.start();
    assert!(relay.has(ANN, is_start) && relay.has(BOB, is_start));
    assert!(!relay.has(EYE, is_start));
    for t in 1..=200u64 {
        relay.tick();
        let horizon = t.checked_sub(DELAY);
        assert_nothing_newer(&relay, EYE, horizon);
        assert_nothing_newer(&relay, LATE, horizon);
        // And not later than need be, in order and without a gap.
        assert_eq!(relay.ticks(EYE), (1..=horizon.unwrap_or(0)).collect::<Vec<_>>(), "at tick {t}");
        assert_eq!(relay.ticks(ANN).last(), Some(&t), "the players play live");
        if t == 77 {
            // Somebody tunes in: the whole match so far, up to where the others are.
            relay.join(LATE, "Late", true);
            assert!(relay.has(LATE, is_start));
        }
        if t >= 77 {
            assert_eq!(relay.ticks(LATE), relay.ticks(EYE), "at tick {t}");
        }
    }
    // Bit for bit what the players got.
    let stream = |conn| -> Vec<NetMsg> {
        relay.got(conn).iter().filter(|m| matches!(m, NetMsg::Tick(b) if b.tick <= 180)).cloned().collect()
    };
    assert_eq!(stream(EYE), stream(ANN));
    assert_eq!(stream(LATE), stream(BOB));
    let start = |conn| relay.got(conn).iter().find(|m| is_start(m)).cloned();
    assert_eq!(start(EYE), start(ANN));
    assert_eq!(start(LATE), start(ANN));
}

#[test]
fn everything_else_the_players_hear_reaches_spectators_late_as_well() {
    let mut relay = Relay::new(config(DELAY));
    relay.join(ANN, "Ann", false);
    relay.join(BOB, "Bob", false);
    relay.join(EYE, "Eye", true);
    relay.start();
    for _ in 0..DELAY + 5 {
        relay.tick();
    }
    let secret = |m: &NetMsg| {
        matches!(
            m,
            NetMsg::ChatFrom { .. }
                | NetMsg::TacticalPause { .. }
                | NetMsg::TacticalPauseVote { .. }
                | NetMsg::SeatStatus { .. }
                | NetMsg::DesyncDetected { .. }
                | NetMsg::FailoverRoster { .. }
        )
    };
    relay.inbox.get_mut(&EYE).unwrap().clear();
    relay.send(ANN, NetMsg::Chat { text: "tiger on the left".into(), team_only: false });
    relay.send(ANN, NetMsg::TacticalPause { paused: true, by: 1 });
    relay.send(BOB, NetMsg::TacticalPause { paused: true, by: 2 });
    assert!(relay.has(BOB, |m| matches!(m, NetMsg::TacticalPause { paused: true, .. })));
    assert!(!relay.has(EYE, secret), "{:?}", relay.got(EYE));
    assert!(relay.has(EYE, |m| matches!(m, NetMsg::SpectatorFeed { on_hold: true, .. })), "why nothing comes");
    // Wall time does not wear the delay down while the match stands still.
    relay.now += 3_600_000;
    relay.core.update(relay.now);
    relay.collect();
    assert_eq!(relay.ticks(EYE), Vec::<u64>::new());
    relay.send(ANN, NetMsg::TacticalPause { paused: false, by: 1 });
    relay.send(BOB, NetMsg::TacticalPause { paused: false, by: 2 });
    relay.core.on_disconnect(BOB, relay.now);
    relay.collect();
    assert!(relay.has(ANN, |m| matches!(m, NetMsg::SeatStatus { player_id: 2, .. })));
    for _ in 0..DELAY - 1 {
        relay.tick();
        assert!(!relay.has(EYE, secret), "{:?}", relay.got(EYE));
        assert!(!relay.has(EYE, |m| matches!(m, NetMsg::Lobby(l) if l.seats[1].status != poz2_net::SeatStatus::Connected)));
    }
    relay.tick();
    assert!(relay.has(EYE, |m| matches!(m, NetMsg::ChatFrom { text, .. } if text.contains("tiger"))));
    assert!(relay.has(EYE, |m| matches!(m, NetMsg::SeatStatus { player_id: 2, .. })));
    assert!(!relay.has(EYE, |m| matches!(m, NetMsg::FailoverRoster { .. })), "never theirs");
    // What spectators say holds no news, so it is not held back.
    relay.send(EYE, NetMsg::Chat { text: "well played".into(), team_only: false });
    assert!(relay.has(ANN, |m| matches!(m, NetMsg::ChatFrom { sender, .. } if sender == "Eye")));
    assert!(relay.has(EYE, |m| matches!(m, NetMsg::ChatFrom { sender, .. } if sender == "Eye")));
}

/// Who tunes in sees who has dropped and whom the AI plays for, as late as everybody else.
#[test]
fn one_who_tunes_in_late_sees_who_has_dropped() {
    let mut relay = Relay::new(SessionConfig { grace_ms: 1_000, ..config(DELAY) });
    relay.join(ANN, "Ann", false);
    relay.join(BOB, "Bob", false);
    relay.join(EYE, "Eye", true);
    relay.start();
    for _ in 0..DELAY + 5 {
        relay.tick();
    }
    relay.core.on_disconnect(BOB, relay.now);
    relay.now += 2_000;
    relay.core.update(relay.now);
    relay.collect();
    // What a client believes of Bob after everything it was sent.
    let bob = |relay: &Relay, conn| {
        relay.got(conn).iter().fold(None, |known, msg| match msg {
            NetMsg::Welcome { lobby, .. } | NetMsg::MatchStart { lobby } | NetMsg::Lobby(lobby) => {
                lobby.seat(2).map(|seat| (seat.status, seat.ai_takeover))
            }
            NetMsg::SeatStatus { player_id: 2, status, ai_takeover } => Some((*status, *ai_takeover)),
            _ => known,
        })
    };
    let (there, gone) = (Some((SeatStatus::Connected, false)), Some((SeatStatus::AiTakeover, true)));
    let mut seen_late = false;
    for (conn, t) in (LATE..).zip(0..DELAY + 5) {
        relay.join(conn, "Late", true);
        let known = bob(&relay, conn);
        assert_eq!(known, bob(&relay, EYE), "{t} ticks after he left");
        assert_eq!(known, if t < DELAY { there } else { gone }, "{t} ticks after he left");
        seen_late |= known == gone;
        assert_nothing_newer(&relay, conn, Some(relay.core.current_tick() - DELAY));
        relay.core.on_disconnect(conn, relay.now);
        relay.tick();
    }
    assert!(seen_late);
}

#[test]
fn a_spectator_is_told_how_far_behind_and_when_it_starts() {
    let mut relay = Relay::new(config(SPECTATOR_DELAY_TICKS));
    relay.join(ANN, "Ann", false);
    relay.join(BOB, "Bob", false);
    relay.start();
    for _ in 0..100 {
        relay.tick();
    }
    relay.join(EYE, "Eye", true);
    let feed = NetMsg::SpectatorFeed { delay_ticks: 960, starts_in_ticks: 860, on_hold: false };
    assert!(relay.got(EYE).contains(&feed), "{:?}", relay.got(EYE));
    assert_nothing_newer(&relay, EYE, None);
    let info = relay.core.broadcast_info();
    assert_eq!((info.running, info.open, info.elapsed_ticks, info.delay_ticks), (true, true, 100, 960));
    assert!(!relay.has(ANN, |m| matches!(m, NetMsg::SpectatorFeed { .. })));

    // The ticks would play out differently on another build.
    relay.join_on(LATE, "Late", true, "0.1.0+0ddba11");
    assert!(relay.has(LATE, |m| matches!(m, NetMsg::Error { message } if message.contains("version mismatch"))));
    assert!(!relay.has(LATE, |m| matches!(m, NetMsg::Welcome { .. })));
}

#[test]
fn the_end_comes_as_late_as_the_rest_and_a_rematch_after_it() {
    let mut relay = Relay::new(SessionConfig { tick_hz: 8, silence_ms: 0, ..config(DELAY) });
    relay.join(ANN, "Ann", false);
    relay.join(BOB, "Bob", false);
    relay.join(EYE, "Eye", true);
    relay.start();
    let run = |relay: &mut Relay, ticks: u64| {
        for _ in 0..ticks {
            relay.now += 125;
            relay.core.update(relay.now);
            relay.collect();
        }
    };
    run(&mut relay, 50);
    assert_eq!(relay.core.current_tick(), 50);
    relay.send(ANN, NetMsg::ReportResult { winning_team: 0 });
    relay.send(BOB, NetMsg::ReportResult { winning_team: 0 });
    let over = |m: &NetMsg| matches!(m, NetMsg::MatchFinished { .. });
    assert!(relay.has(ANN, over) && !relay.has(EYE, over));
    assert!(relay.core.broadcast_info().draining);
    run(&mut relay, 7);
    assert_eq!(relay.ticks(EYE).last(), Some(&37), "the end plays at the pace of the match");
    // The players go again at once. The spectators still see the first match to its end.
    relay.send(ANN, NetMsg::RequestRematch { swap_sides: false });
    assert!(relay.has(ANN, |m| matches!(m, NetMsg::Rematch { .. })));
    relay.start();
    let first = relay.got(EYE).len();
    run(&mut relay, 12);
    assert!(!relay.has(EYE, over));
    assert_eq!(relay.ticks(EYE).last(), Some(&49));
    // Whoever tunes in now starts where the others are: in the first match.
    relay.join(LATE, "Late", true);
    assert_eq!(relay.ticks(LATE), relay.ticks(EYE));
    run(&mut relay, DELAY + 3);
    let tail = &relay.got(EYE)[first..];
    let at = |pred: &dyn Fn(&NetMsg) -> bool| tail.iter().position(pred).expect("sent");
    let (end, again) = (at(&over), at(&is_start));
    assert!(end < at(&|m| matches!(m, NetMsg::Rematch { .. })) && end < again);
    assert!(tail[again..].iter().any(|m| matches!(m, NetMsg::Tick(b) if b.tick == 1)));
    let newest = relay.core.current_tick();
    let second = tail[again..].iter().filter_map(|m| if let NetMsg::Tick(b) = m { Some(b.tick) } else { None }).max();
    assert_eq!(second, Some(newest - DELAY));
}

#[test]
fn a_host_that_takes_over_keeps_the_delay() {
    let mut relay = Relay::new(config(DELAY));
    relay.join(ANN, "Ann", false);
    relay.join(BOB, "Bob", false);
    relay.start();
    for _ in 0..60 {
        relay.tick();
    }
    let seed = |history| ServerSeed {
        lobby: relay.core.lobby(),
        seat_digests: Vec::new(),
        tick: 60,
        state_hash: 7,
        snapshot_bytes: vec![1],
        history,
    };
    let whole = relay.core.history().to_vec();
    let promote = |history| Relay {
        core: SessionCore::from_seed(config(DELAY), PrivateEloStore::in_memory(), seed(history), 0),
        inbox: BTreeMap::new(),
        now: 0,
    };
    let mut next = promote(whole.clone());
    next.join(EYE, "Eye", true);
    assert_eq!(next.ticks(EYE), (1..=40).collect::<Vec<_>>());
    next.core.seal_tick().unwrap();
    next.collect();
    assert_eq!(next.ticks(EYE).last(), Some(&41));
    // A host without the first ticks cannot show the match, and does not send half of it.
    let mut torn = promote(whole[30..].to_vec());
    torn.join(EYE, "Eye", true);
    assert_eq!(torn.ticks(EYE), Vec::<u64>::new());
    assert!(torn.has(EYE, |m| matches!(m, NetMsg::Error { .. })) && !torn.core.broadcast_info().open);
}

// ---- the real simulation over real sockets -----------------------------------------------

const LONG: Duration = Duration::from_secs(60);

/// A flat field with the two armies' starts 70 m apart.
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
        vfs_base: "watched_field".into(),
        info: ScenarioInfo {
            scenario_name: "watched_field".into(),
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

/// A connected game: it builds the world the match starts with and steps it on every tick.
struct Node {
    peer: GamePeer,
    world: Option<SimWorld>,
    hashes: BTreeMap<u64, u64>,
}

impl Node {
    fn join(addr: &str, name: &str, spectator: bool) -> Self {
        let cfg = PeerConfig { name: name.into(), spectator, ..PeerConfig::default() };
        Self { peer: GamePeer::connect(addr, cfg).expect("connect"), world: None, hashes: BTreeMap::new() }
    }

    fn build(lobby: &SessionLobby) -> SimWorld {
        let players: Vec<(u8, Faction)> =
            lobby.seats.iter().map(|s| (s.team, Faction::from_code(&s.faction_code).expect("army"))).collect();
        let setup = MatchSetup { seed: lobby.seed, players };
        SimWorld::from_map_with_rules(field(lobby.seats.len()), ArmyStatsDb::defaults(), &setup, &lobby.rules)
    }

    fn pump(&mut self) {
        for event in self.peer.poll() {
            match event {
                PeerEvent::Net(NetMsg::MatchStart { lobby }) => self.world = Some(Self::build(&lobby)),
                PeerEvent::Net(NetMsg::Tick(bundle)) => {
                    let world = self.world.as_mut().expect("the start comes first");
                    assert_eq!(bundle.tick, world.tick + 1, "every tick once and in order");
                    for (seat, commands) in &bundle.player_commands {
                        world.apply_commands(seat - 1, commands);
                    }
                    world.step();
                    self.hashes.insert(world.tick, world.state_hash());
                    self.peer.report_hash(world.tick, world.state_hash());
                }
                PeerEvent::Net(NetMsg::ResyncSnapshot { .. }) => panic!("a snapshot of the live world"),
                PeerEvent::Net(NetMsg::Error { message }) => panic!("{message}"),
                _ => {}
            }
        }
    }

    fn tick(&self) -> u64 {
        self.world.as_ref().map_or(0, |w| w.tick)
    }

    /// Everyone into the enemy: across the middle of the field, but short of his headquarters
    /// at 35 m. An attack-move onto a building is an order to shoot that building and nothing
    /// else; both armies then stood side by side firing at each other's base, and only a stray
    /// shot of a fresh recruit, which the match seed decided, ever hurt anybody (BUG-726).
    fn attack(&mut self) {
        let world = self.world.as_ref().expect("world");
        let me = self.peer.player_id().expect("a seat") - 1;
        let to = if world.players[usize::from(me)].team == 0 { 15.0 } else { -15.0 };
        let squads = world.squads.values().filter(|s| s.owner == me && s.models > 0);
        let orders = squads.map(|s| SimCommand::AttackMove { squad_id: s.id, x: to, z: 0.7 }).collect();
        self.peer.send_commands(orders).expect("send");
    }
}

fn pump_until(nodes: &mut [&mut Node], what: &str, mut done: impl FnMut(&[&mut Node]) -> bool) {
    let start = Instant::now();
    loop {
        nodes.iter_mut().for_each(|n| n.pump());
        if done(nodes) {
            return;
        }
        assert!(start.elapsed() < LONG, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_delayed_spectator_sees_the_very_match_the_players_play() {
    const BEHIND: u64 = 48;
    const LENGTH: u64 = 640;
    let server = GameServer::bind("127.0.0.1:0", config(BEHIND), PrivateEloStore::in_memory()).unwrap();
    let addr = server.local_addr().to_string();
    let mut ann = Node::join(&addr, "Ann", false);
    pump_until(&mut [&mut ann], "Ann's seat", |n| n[0].peer.player_id().is_some());
    let mut bob = Node::join(&addr, "Bob", false);
    pump_until(&mut [&mut bob], "Bob's seat", |n| n[0].peer.player_id().is_some());
    let mut eye = Node::join(&addr, "Eye", true);
    pump_until(&mut [&mut eye], "the spectator", |_| server.lobby().spectators.len() == 1);
    for node in [&mut ann, &mut bob] {
        node.peer.send(NetMsg::SetReady { ready: true }).unwrap();
    }
    pump_until(&mut [&mut ann, &mut bob], "both ready", |_| {
        server.phase() == SessionPhase::InMatch || server.lobby().occupied().all(|s| s.ready)
    });
    if server.phase() == SessionPhase::Lobby {
        ann.peer.send(NetMsg::ForceStart).unwrap();
    }
    pump_until(&mut [&mut ann, &mut bob], "the start", |n| n.iter().all(|n| n.world.is_some()));

    let mut late: Option<Node> = None;
    for turn in 1..=LENGTH {
        if turn == 2 {
            for node in [&mut ann, &mut bob] {
                let recruits = vec![SimCommand::Produce { role: SquadRole::LineInfantry }; 2];
                node.peer.send_commands(recruits).expect("send");
            }
        }
        if turn % 40 == 5 {
            ann.attack();
            bob.attack();
        }
        server.seal_tick().expect("a running match");
        pump_until(&mut [&mut ann, &mut bob], "the tick", |n| n.iter().all(|n| n.tick() == turn));
        for watcher in std::iter::once(&mut eye).chain(late.as_mut()) {
            watcher.pump();
            assert!(watcher.tick() + BEHIND <= turn || watcher.tick() == 0, "saw {} at {turn}", watcher.tick());
        }
        if turn == 200 {
            late = Some(Node::join(&addr, "Late", true));
        }
    }
    let mut late = late.expect("joined");
    let seen = LENGTH - BEHIND;
    pump_until(&mut [&mut eye, &mut late], "the spectators to arrive", |n| n.iter().all(|n| n.tick() >= seen));
    thread::sleep(Duration::from_millis(100));
    for watcher in [&mut eye, &mut late] {
        watcher.pump();
        assert_eq!(watcher.tick(), seen, "not one tick more");
        assert_eq!(watcher.hashes.len() as u64, seen);
        for (tick, hash) in &watcher.hashes {
            assert_eq!(ann.hashes[tick], *hash, "tick {tick}");
        }
    }
    assert_eq!(ann.hashes, bob.hashes);
    let fought: f32 = eye.world.as_ref().unwrap().match_stats.players.iter().map(|p| p.damage_dealt).sum();
    assert!(fought > 0.0, "there was something to see");
}
