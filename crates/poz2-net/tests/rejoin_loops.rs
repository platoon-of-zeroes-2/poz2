//! A player who drops out of a running match and comes back must get back in, or be told why
//! not, once: never bounce off the host again and again.

use std::thread;
use std::time::{Duration, Instant};

use poz2_net::{
    GamePeer, GameServer, NetMsg, PeerConfig, PeerEvent, PrivateEloStore, SessionConfig, TeamSize,
};

const WAIT: Duration = Duration::from_secs(10);

/// The "world" of these tests: its hash is a function of the tick.
fn hash(tick: u64) -> u64 {
    tick.wrapping_mul(0x9E37_79B9) ^ 0xC0E2
}

struct Player {
    peer: GamePeer,
    /// This game's world never agrees with the match, whatever it is sent.
    broken: bool,
    returns: usize,
    ended: Option<String>,
}

impl Player {
    fn new(addr: &str, name: &str, token: Option<u64>) -> Self {
        let cfg = PeerConfig { name: name.into(), reconnect_token: token, ..PeerConfig::default() };
        Self { peer: GamePeer::connect(addr, cfg).unwrap(), broken: false, returns: 0, ended: None }
    }

    fn pump(&mut self) {
        for event in self.peer.poll() {
            match event {
                PeerEvent::Net(NetMsg::Tick(bundle)) => {
                    self.peer.report_hash(bundle.tick, hash(bundle.tick) ^ u64::from(self.broken));
                }
                PeerEvent::Net(NetMsg::SnapshotRequest { .. }) => {
                    let tick = self.peer.history().last().map_or(0, |bundle| bundle.tick);
                    self.peer.provide_snapshot(tick, hash(tick), vec![1, 2, 3]);
                }
                PeerEvent::Net(NetMsg::ResyncSnapshot { tick, catch_up, .. }) => {
                    let at = catch_up.last().map_or(tick, |bundle| bundle.tick);
                    self.peer.ack_resync(at, hash(at), !self.broken);
                }
                PeerEvent::Reconnected { .. } => self.returns += 1,
                PeerEvent::Disconnected { reason } => self.ended = Some(reason),
                _ => {}
            }
        }
    }
}

fn pump_for(players: &mut [&mut Player], time: Duration) {
    let start = Instant::now();
    while start.elapsed() < time {
        players.iter_mut().for_each(|p| p.pump());
        thread::sleep(Duration::from_millis(2));
    }
}

fn pump_until(players: &mut [&mut Player], what: &str, done: impl Fn(&[&mut Player]) -> bool) {
    let start = Instant::now();
    while !done(players) {
        assert!(start.elapsed() < WAIT, "timed out waiting for {what}");
        players.iter_mut().for_each(|p| p.pump());
        thread::sleep(Duration::from_millis(2));
    }
}

/// Ann and Bob in a running 1v1.
fn running_match() -> (GameServer, Player, Player) {
    let cfg = SessionConfig {
        team_size: TeamSize::OneVOne,
        tick_hz: 40,
        hash_interval: 4,
        grace_ms: 300,
        start_countdown_ms: 0,
        ..SessionConfig::default()
    };
    let server = GameServer::bind("127.0.0.1:0", cfg, PrivateEloStore::in_memory()).unwrap();
    let addr = server.local_addr().to_string();
    let mut ann = Player::new(&addr, "ann", None);
    pump_until(&mut [&mut ann], "ann's seat", |p| p[0].peer.player_id().is_some());
    let mut bob = Player::new(&addr, "bob", None);
    pump_until(&mut [&mut ann, &mut bob], "bob's seat", |p| p[1].peer.player_id().is_some());
    ann.peer.send(NetMsg::ForceStart).unwrap();
    pump_until(&mut [&mut ann, &mut bob], "ticks", |p| p.iter().all(|p| p.peer.history().len() > 8));
    (server, ann, bob)
}

/// Rejoining while the old connection is still up (a second game, or the first one coming back
/// by itself): the two used to push each other out of the seat without end.
#[test]
fn joining_again_ends_the_old_connection_for_good() {
    let (server, mut ann, mut old) = running_match();
    let addr = server.local_addr().to_string();
    let mut new = Player::new(&addr, "bob", old.peer.reconnect_token());
    pump_for(&mut [&mut ann, &mut old, &mut new], Duration::from_secs(3));
    assert_eq!((old.returns, new.returns), (0, 0), "nobody was pushed out and came back");
    assert!(old.ended.as_deref().is_some_and(|why| why.contains("another connection")), "{:?}", old.ended);
    assert!(new.ended.is_none() && new.peer.is_connected());
    assert_eq!(server.lobby().seat(2).unwrap().status, poz2_net::SeatStatus::Connected);
}

/// A game whose world cannot be brought in step was dropped after three resyncs, came back by
/// itself, was dropped again, and so on.
#[test]
fn a_world_that_never_agrees_ends_with_a_reason() {
    let (server, mut ann, mut bob) = running_match();
    bob.broken = true;
    pump_for(&mut [&mut ann, &mut bob], Duration::from_secs(4));
    assert!(bob.returns <= 1, "came back {} times", bob.returns);
    assert!(bob.ended.as_deref().is_some_and(|why| why.contains("resync failed")), "{:?}", bob.ended);
    assert!(ann.ended.is_none() && ann.returns == 0);

    // The seat is still Bob's: with a sound game, Rejoin works.
    let mut back = Player::new(&server.local_addr().to_string(), "bob", bob.peer.reconnect_token());
    pump_until(&mut [&mut ann, &mut back], "bob in step", |_| {
        server.lobby().seat(2).unwrap().status == poz2_net::SeatStatus::Connected
    });
    assert_eq!(back.returns, 0);
}

/// Dropping and rejoining many times over gets the player in every time.
#[test]
fn every_one_of_many_rejoins_gets_back_in() {
    let (server, mut ann, bob) = running_match();
    let addr = server.local_addr().to_string();
    let token = bob.peer.reconnect_token();
    drop(bob);
    for round in 0..25 {
        let mut back = Player::new(&addr, "bob", token);
        pump_until(&mut [&mut ann, &mut back], "bob in step", |p| {
            p[1].peer.player_id() == Some(2) && server.lobby().seat(2).unwrap().status == poz2_net::SeatStatus::Connected
        });
        assert_eq!((back.returns, back.ended.as_deref()), (0, None), "round {round}");
    }
    assert!(ann.ended.is_none() && ann.returns == 0);
}
