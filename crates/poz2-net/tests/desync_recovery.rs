//! A player whose match is no longer everybody's: all players hear of it, nobody plays on
//! unawares, and one message brings the player back. On a LAN/P2P host with real clients on
//! 127.0.0.1, and in a session with a clock of its own. And a host who does not wait for "Ready".

use std::thread;
use std::time::{Duration, Instant};

use poz2_net::{
    ConnId, DesyncEvent, HostEvent, LobbySlot, MatchLobbyConfig, NetClient, NetHost, NetMsg, Outbound, PrivateEloStore,
    ResyncMsg, ResyncReason, SeatStatus, ServerMsg, SessionConfig, SessionCore, SessionPhase, SlotController, TickBundle,
    default_ai_level,
};

const WAIT: Duration = Duration::from_secs(15);

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < WAIT, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(2));
    }
}

/// A world small enough for a test: a running sum of its ticks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Toy {
    tick: u64,
    sum: u64,
}

impl Toy {
    const NEW: Self = Self { tick: 0, sum: 7 };

    fn hash(self) -> u64 {
        self.sum.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ self.tick
    }

    fn step(&mut self) {
        self.sum = self.sum.wrapping_mul(31).wrapping_add(self.tick);
        self.tick += 1;
    }

    fn bytes(self) -> Vec<u8> {
        [self.tick.to_le_bytes(), self.sum.to_le_bytes()].concat()
    }

    fn load(bytes: &[u8]) -> Self {
        let word = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
        Self { tick: word(0), sum: word(8) }
    }
}

// ---- LAN and P2P host ------------------------------------------------------------------

fn slot(player_id: u8, team: u8, controller: SlotController) -> LobbySlot {
    LobbySlot {
        player_id,
        team,
        faction_code: if team == 0 { "soviet" } else { "german" }.into(),
        controller,
        ready: false,
        ai_level: default_ai_level(),
        client_version: String::new(),
        ai_persona: String::new(),
        commanders: Vec::new(),
        bulletins: Vec::new(),
    }
}

/// The hosting player's game: seals a tick unless the match waits, and hands in its world.
struct HostGame {
    net: NetHost,
    world: Toy,
    events: Vec<DesyncEvent>,
}

impl HostGame {
    fn room() -> Self {
        let lobby = MatchLobbyConfig {
            match_id: 96,
            map_path: "data/maps/4p_semois".into(),
            seed: 1,
            slots: vec![
                slot(1, 0, SlotController::Human { name: "Host".into(), connected: true }),
                slot(2, 0, SlotController::Empty),
                slot(3, 1, SlotController::Empty),
                slot(4, 1, SlotController::Empty),
            ],
            started: false,
            rules: poz2_sim::MatchRules::default(),
            host_release: None,
            active_mods: Vec::new(),
            mod_set_hash: String::new(),
            stats_hash: String::new(),
            start_picks: Vec::new(),
            map_sides_randomized: false,
            swap_map_sides: false,
            launch_countdown_ms: None,
            tuning_mods: Default::default(),
        };
        Self { net: NetHost::bind("127.0.0.1:0", lobby).unwrap(), world: Toy::NEW, events: Vec::new() }
    }

    fn turn(&mut self) {
        for event in self.net.poll_desync_events() {
            if event == DesyncEvent::SnapshotWanted {
                let world = self.world;
                self.net.provide_resync_snapshot(world.tick, world.hash(), &world.bytes()).unwrap();
            }
            self.events.push(event);
        }
        if !self.net.is_desync_paused() {
            let tick = self.world.tick;
            self.net.seal_and_broadcast_tick(tick, tick.is_multiple_of(4).then(|| self.world.hash()));
            self.world.step();
        }
    }
}

struct GuestGame {
    net: NetClient,
    world: Toy,
    alerts: Vec<(Vec<u8>, Vec<String>)>,
    resolved: usize,
    errors: Vec<String>,
    /// Presses the Resync button as soon as it is named in an alert.
    presses_resync: bool,
    seat: u8,
}

impl GuestGame {
    fn join(host: &HostGame, name: &str) -> Self {
        let net = NetClient::connect(&host.net.local_addr().unwrap().to_string(), name, None).unwrap();
        let mut game = Self {
            net,
            world: Toy::NEW,
            alerts: Vec::new(),
            resolved: 0,
            errors: Vec::new(),
            presses_resync: true,
            seat: 0,
        };
        until("the welcome", || {
            game.turn();
            game.seat != 0
        });
        game
    }

    fn play(&mut self, bundle: &TickBundle) {
        assert_eq!(bundle.tick, self.world.tick, "seat {} gets its ticks in order", self.seat);
        if bundle.host_state_hash.is_some() {
            let _ = self.net.report_state_hash(bundle.tick, self.world.hash());
        }
        self.world.step();
    }

    fn turn(&mut self) {
        for msg in self.net.poll_resync() {
            match msg {
                ResyncMsg::DesyncAlert { players, names, .. } => {
                    if self.presses_resync && players.contains(&self.seat) {
                        self.net.request_resync().unwrap();
                    }
                    self.alerts.push((players, names));
                }
                ResyncMsg::ResyncSnapshot { tick, state_hash, snapshot_bytes, catch_up } => {
                    self.world = Toy::load(&snapshot_bytes);
                    assert_eq!((self.world.tick, self.world.hash()), (tick, state_hash));
                    self.net.ack_resync(tick, self.world.hash()).unwrap();
                    catch_up.iter().for_each(|bundle| self.play(bundle));
                }
                ResyncMsg::DesyncResolved { .. } => self.resolved += 1,
            }
        }
        for msg in self.net.poll_messages() {
            match msg {
                ServerMsg::Welcome { assigned_player_id, .. } => self.seat = assigned_player_id,
                ServerMsg::TickAdvance(bundle) => self.play(&bundle),
                ServerMsg::RejoinCatchup { assigned_player_id, history, .. } => {
                    self.seat = assigned_player_id;
                    self.world = Toy::NEW;
                    history.iter().for_each(|bundle| self.play(bundle));
                }
                ServerMsg::Error { message } => self.errors.push(message),
                _ => {}
            }
        }
    }
}

fn started_with(names: [&str; 2]) -> (HostGame, [GuestGame; 2]) {
    let mut host = HostGame::room();
    let mut guests = names.map(|name| GuestGame::join(&host, name));
    host.net.start_match().unwrap();
    until("the first ticks", || {
        host.turn();
        guests.iter_mut().for_each(GuestGame::turn);
        guests.iter().all(|g| g.world.tick > 6)
    });
    (host, guests)
}

/// Both guests hear of the desync of one, the match stands still, and it goes on by itself once
/// that one has the host's world.
#[test]
fn a_desynced_guest_stops_the_match_for_everybody_until_it_has_the_hosts_world() {
    let (mut host, mut guests) = started_with(["Ann", "Bob"]);
    guests[1].presses_resync = false;
    guests[1].world.sum ^= 1;
    until("the alert at everybody", || {
        host.turn();
        guests.iter_mut().for_each(GuestGame::turn);
        guests.iter().all(|g| !g.alerts.is_empty())
    });
    let bob = guests[1].seat;
    for guest in &guests {
        assert_eq!(guest.alerts, [(vec![bob], vec!["Bob".to_string()])], "told once, and who it is");
    }
    assert!(host.net.is_desync_paused());
    assert_eq!(host.net.desynced_players(), [bob]);
    assert!(host.events.iter().any(|e| matches!(e, DesyncEvent::Detected { players, .. } if players == &[bob])));

    let stood = host.world.tick;
    for _ in 0..20 {
        host.turn();
        guests.iter_mut().for_each(GuestGame::turn);
    }
    assert_eq!(host.world.tick, stood, "nobody plays on");

    guests[1].net.request_resync().unwrap();
    until("the match to go on", || {
        host.turn();
        guests.iter_mut().for_each(GuestGame::turn);
        host.world.tick > stood + 20 && guests.iter().all(|g| g.world.tick > stood + 12)
    });
    assert!(host.events.contains(&DesyncEvent::Resolved));
    assert!(guests.iter().all(|g| g.resolved == 1 && g.alerts.len() == 1), "and stays in step");
    // Ticks still on the way aside, all three play the same match.
    let target = host.world.tick;
    until("the last ticks", || {
        guests.iter_mut().for_each(GuestGame::turn);
        guests.iter().all(|g| g.world.tick == target)
    });
    assert!(guests.iter().all(|g| g.world == host.world));
}

/// A guest may ask for the host's world without an alert; that stops nobody.
#[test]
fn a_guest_may_ask_for_the_hosts_world_at_any_time() {
    let (mut host, mut guests) = started_with(["Ann", "Bob"]);
    guests[0].world.sum ^= 4;
    guests[0].presses_resync = false;
    guests[0].net.request_resync().unwrap();
    // The host learns of the wish or of the wrong hash first; either way it ends well.
    let goal = host.world.tick + 40;
    until("both in step", || {
        host.turn();
        guests.iter_mut().for_each(GuestGame::turn);
        if host.net.is_desync_paused() {
            let _ = guests[0].net.request_resync();
        }
        host.world.tick > goal && guests.iter().all(|g| g.world.tick + 8 > goal)
    });
    let target = host.world.tick;
    until("the last ticks", || {
        guests.iter_mut().for_each(GuestGame::turn);
        guests.iter().all(|g| g.world.tick == target)
    });
    assert!(guests.iter().all(|g| g.world == host.world));
}

/// Rejoining needs neither an address, a room code nor a token typed again, and ends the wait.
#[test]
fn one_call_rejoins_the_same_seat_and_the_match_goes_on() {
    let (mut host, mut guests) = started_with(["Ann", "Bob"]);
    let bob = guests[1].seat;
    guests[1].presses_resync = false;
    guests[1].world.sum ^= 1;
    until("the alert", || {
        host.turn();
        guests.iter_mut().for_each(GuestGame::turn);
        !guests[1].alerts.is_empty()
    });
    guests[1].net = guests[1].net.rejoin().unwrap();
    guests[1].seat = 0;
    let stood = host.world.tick;
    until("the match to go on", || {
        host.turn();
        guests.iter_mut().for_each(GuestGame::turn);
        host.world.tick > stood + 10 && guests[1].seat == bob && guests[1].world.tick > stood
    });
    assert!(!host.net.is_desync_paused());
    assert_eq!(guests[1].alerts.len(), 1);
}

/// The host need not wait for a player whose game cannot be brought back.
#[test]
fn the_host_may_go_on_without_a_desynced_guest() {
    let (mut host, mut guests) = started_with(["Ann", "Bob"]);
    guests[1].presses_resync = false;
    guests[1].world.sum ^= 1;
    until("the alert", || {
        host.turn();
        guests.iter_mut().for_each(GuestGame::turn);
        !guests[1].alerts.is_empty()
    });
    host.net.drop_desynced_players();
    until("Bob to hear why", || {
        host.turn();
        guests.iter_mut().for_each(GuestGame::turn);
        guests[1].errors.iter().any(|e| e.starts_with("out of step")) && guests[0].resolved == 1
    });
    assert!(!host.net.is_desync_paused());
    let seat = host.net.lobby().slots.iter().find(|s| s.player_id == guests[1].seat).cloned().unwrap();
    assert_eq!(seat.controller, SlotController::Human { name: "Bob".into(), connected: false }, "Bob may come back");
}

/// Start is the host's word: who has not pressed Ready still shows as not ready, and plays.
#[test]
fn the_host_starts_without_everybodys_ready() {
    let mut host = HostGame::room();
    host.net.set_start_countdown_ms(0);
    let ann = GuestGame::join(&host, "Ann");
    assert!(host.net.lobby().slots.iter().all(|slot| !slot.ready));
    // Two Allies are no match; Ann goes to the Axis.
    host.net.move_seat(ann.seat).unwrap();
    host.net.begin_start().unwrap();
    host.turn();
    assert!(host.net.lobby().started);
    assert!(host.net.poll_events().contains(&HostEvent::MatchStarted));
}

// ---- sessions --------------------------------------------------------------------------

fn sent_to(out: &[Outbound], conn: ConnId) -> Vec<NetMsg> {
    out.iter()
        .filter_map(|o| match o {
            Outbound::Send { to, msg } if to.contains(&conn) => Some(msg.clone()),
            _ => None,
        })
        .collect()
}

/// A 2v2 without a "Ready" from anybody, four ticks old. Connection n holds seat n.
fn session() -> SessionCore {
    let cfg = SessionConfig {
        tick_hz: 0,
        hash_interval: 4,
        start_countdown_ms: 0,
        ..SessionConfig::default()
    };
    let mut core = SessionCore::new(cfg, PrivateEloStore::in_memory());
    for conn in 1..=4 {
        core.on_connect(conn, 0);
        let hello = NetMsg::Hello {
            name: format!("p{conn}"),
            reconnect_token: None,
            failover_addr: None,
            resume: None,
            spectator: false,
            client_version: String::new(),
            stats_hash: String::new(),
            pubkey_hex: None,
            room_id: None,
        };
        core.on_message(conn, hello, 0);
    }
    assert!(core.lobby().seats.iter().all(|seat| !seat.ready));
    core.on_message(1, NetMsg::ForceStart, 0);
    assert_eq!(core.phase(), SessionPhase::InMatch, "the lobby host does not wait for the ready check");
    for _ in 0..4 {
        core.seal_tick();
    }
    core.drain_outbound();
    core
}

fn hashes(core: &mut SessionCore, tick: u64, odd: ConnId, now_ms: u64) {
    for conn in 1..=4 {
        core.on_message(conn, NetMsg::StateHash { tick, hash: if conn == odd { 99 } else { 10 } }, now_ms);
    }
}

#[test]
fn a_session_tells_every_player_pauses_and_goes_on_after_the_resync() {
    let mut core = session();
    hashes(&mut core, 4, 3, 5);
    let out = core.drain_outbound();
    for conn in 1..=4 {
        let got = sent_to(&out, conn);
        let alert = NetMsg::DesyncAlert { tick: 4, players: vec![3], names: vec!["p3".into()] };
        assert!(got.contains(&alert), "player {conn} hears of it");
        assert!(got.iter().any(|m| matches!(m, NetMsg::TacticalPause { paused: true, .. })));
    }
    assert!(core.lobby().paused && core.seal_tick().is_none(), "nobody plays on");
    assert!(sent_to(&out, 1).contains(&NetMsg::SnapshotRequest { reason: ResyncReason::Desync }));

    core.on_message(1, NetMsg::SnapshotOffer { tick: 4, state_hash: 10, snapshot_bytes: vec![1, 2] }, 6);
    assert!(core.lobby().paused, "the world is on its way, not loaded");
    core.on_message(3, NetMsg::ResyncAck { tick: 4, state_hash: 10, ok: true }, 7);
    let out = core.drain_outbound();
    for conn in 1..=4 {
        let got = sent_to(&out, conn);
        assert!(got.contains(&NetMsg::DesyncResolved { tick: 4 }));
        assert!(got.iter().any(|m| matches!(m, NetMsg::TacticalPause { paused: false, .. })));
    }
    assert!(core.seal_tick().is_some());
}

#[test]
fn a_session_does_not_wait_for_ever_nor_end_a_pause_the_players_called() {
    // Player 3 never loads the world: let go after a minute.
    let mut core = session();
    hashes(&mut core, 4, 3, 5);
    core.on_message(1, NetMsg::SnapshotOffer { tick: 4, state_hash: 10, snapshot_bytes: vec![1] }, 6);
    for now in (0..60_000).step_by(1_000) {
        for conn in 1..=4 {
            core.on_message(conn, NetMsg::Ping { seq: 0 }, now);
        }
        core.update(now);
        assert!(core.lobby().paused);
    }
    core.update(60_010);
    assert!(!core.lobby().paused);
    assert_eq!(core.lobby().seat(3).unwrap().status, SeatStatus::Disconnected);

    // A pause both teams wanted outlives a resync.
    let mut core = session();
    for conn in 1..=4 {
        core.on_message(conn, NetMsg::TacticalPause { paused: true, by: 0 }, 1);
        if core.lobby().paused {
            break;
        }
    }
    hashes(&mut core, 4, 3, 5);
    core.on_message(1, NetMsg::SnapshotOffer { tick: 4, state_hash: 10, snapshot_bytes: vec![1] }, 6);
    core.on_message(3, NetMsg::ResyncAck { tick: 4, state_hash: 10, ok: true }, 7);
    assert_eq!(core.lobby().seat(3).unwrap().status, SeatStatus::Connected);
    assert!(core.lobby().paused);
}

#[test]
fn a_session_player_may_ask_for_the_matchs_world() {
    let mut core = session();
    hashes(&mut core, 4, 0, 5);
    core.drain_outbound();
    core.on_message(2, NetMsg::RequestResync, 6);
    core.on_message(2, NetMsg::RequestResync, 6);
    let asked: usize = (1..=4)
        .map(|conn| sent_to(&core.drain_outbound(), conn).iter().filter(|m| matches!(m, NetMsg::SnapshotRequest { .. })).count())
        .sum();
    assert_eq!(asked, 1, "one snapshot for however many clicks");
    core.on_message(1, NetMsg::SnapshotOffer { tick: 4, state_hash: 10, snapshot_bytes: vec![1] }, 7);
    assert!(sent_to(&core.drain_outbound(), 2).iter().any(|m| matches!(m, NetMsg::ResyncSnapshot { tick: 4, .. })));
    assert!(!core.lobby().paused, "the others play on meanwhile");
}
