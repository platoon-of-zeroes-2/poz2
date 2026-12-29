//! The seconds before the first tick on a session server: it waits until every battlefield
//! stands, then for the count everybody is shown (#29). [`SessionCore`] is driven by hand, a
//! step of its clock at a time.

use std::collections::BTreeMap;

use poz2_net::{
    ConnId, NetMsg, OPENING_HOLD_MS, OPENING_WAIT_MS, Outbound, PrivateEloStore, ServerSeed, SessionConfig,
    SessionCore, SessionPhase, TeamSize,
};
use poz2_sim::SimCommand;

const ANN: ConnId = 1;
const BOB: ConnId = 2;
/// One step of the server's clock.
const STEP: u64 = 50;
/// The first tick is sealed one tick's length after the hold.
const TICK_MS: u64 = 125;

struct Table {
    core: SessionCore,
    inbox: BTreeMap<ConnId, Vec<NetMsg>>,
    now: u64,
}

fn config() -> SessionConfig {
    SessionConfig {
        team_size: TeamSize::OneVOne,
        tick_hz: 8,
        start_countdown_ms: 0,
        spectator_delay_ticks: 0,
        opening_hold_ms: OPENING_HOLD_MS,
        ..SessionConfig::default()
    }
}

fn hello(name: &str, token: Option<u64>, build: &str) -> NetMsg {
    NetMsg::Hello {
        name: name.into(),
        reconnect_token: token,
        failover_addr: None,
        resume: None,
        spectator: false,
        client_version: build.into(),
        stats_hash: String::new(),
        pubkey_hex: None,
        room_id: None,
    }
}

impl Table {
    fn of(core: SessionCore) -> Self {
        Self { core, inbox: BTreeMap::new(), now: 0 }
    }

    /// Ann and Bob on `builds`, their match just started.
    fn started(cfg: SessionConfig, builds: [&str; 2]) -> Self {
        let mut table = Self::of(SessionCore::new(cfg, PrivateEloStore::in_memory()));
        for (conn, name, build) in [(ANN, "Ann", builds[0]), (BOB, "Bob", builds[1])] {
            table.core.on_connect(conn, table.now);
            table.send(conn, hello(name, None, build));
        }
        table.start();
        table
    }

    fn start(&mut self) {
        self.send(ANN, NetMsg::SetReady { ready: true });
        self.send(BOB, NetMsg::SetReady { ready: true });
        assert_eq!(self.core.phase(), SessionPhase::InMatch);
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

    fn stands(&mut self, conn: ConnId) {
        let match_id = self.core.lobby().match_id;
        self.send(conn, NetMsg::WorldReady { match_id });
    }

    fn pass(&mut self, ms: u64) {
        let until = self.now + ms;
        while self.now < until {
            self.now = (self.now + STEP).min(until);
            self.core.update(self.now);
            self.collect();
        }
    }

    /// Runs on until the first tick and says how long that took.
    fn first_tick_after(&mut self) -> u64 {
        let from = self.now;
        while self.core.current_tick() == 0 {
            assert!(self.now - from < 60_000, "the match never begins");
            self.pass(STEP);
        }
        self.now - from
    }

    fn counts(&self, conn: ConnId) -> Vec<u32> {
        let got = self.inbox.get(&conn).map_or(&[][..], Vec::as_slice);
        got.iter().filter_map(|m| if let NetMsg::OpeningCount { ms } = m { Some(*ms) } else { None }).collect()
    }

    fn token(&self, conn: ConnId) -> u64 {
        let welcome = |m: &NetMsg| if let NetMsg::Welcome { reconnect_token, .. } = m { Some(*reconnect_token) } else { None };
        self.inbox[&conn].iter().find_map(welcome).expect("a welcome")
    }
}

/// The two are the same but for the step the clock takes at a time.
fn about(got: u64, want: u64) -> bool {
    got.abs_diff(want) <= 2 * STEP
}

fn ours() -> String {
    poz2_version::wire_version()
}

#[test]
fn no_tick_before_everybody_stands_and_three_seconds_are_over() {
    let ours = ours();
    let mut table = Table::started(config(), [&ours, &ours]);
    table.stands(ANN);
    table.pass(4_000);
    assert_eq!(table.core.current_tick(), 0, "Bob still reads the map");
    assert!(table.counts(ANN).is_empty());
    // An order given while the others load is not lost.
    table.send(ANN, NetMsg::Commands { commands: vec![SimCommand::Stop { squad_id: 7 }] });
    table.stands(BOB);
    let took = table.first_tick_after();
    assert!(about(took, u64::from(OPENING_HOLD_MS) + TICK_MS), "{took} ms");
    for conn in [ANN, BOB] {
        assert_eq!(table.counts(conn), [OPENING_HOLD_MS], "both are told once");
    }
    assert!(!table.core.history()[0].player_commands.is_empty());
    // The time that was waited is not made up for.
    table.pass(1_000);
    assert!((8..=10).contains(&table.core.current_tick()), "{}", table.core.current_tick());
}

#[test]
fn a_player_who_never_loads_is_not_waited_for_long() {
    let ours = ours();
    let mut table = Table::started(config(), [&ours, &ours]);
    table.stands(ANN);
    // A word about another match does not count.
    table.send(BOB, NetMsg::WorldReady { match_id: table.core.lobby().match_id ^ 1 });
    let took = table.first_tick_after();
    assert!(about(took, OPENING_WAIT_MS + u64::from(OPENING_HOLD_MS) + TICK_MS), "{took} ms");
}

#[test]
fn one_who_drops_is_not_waited_for_and_gets_the_rest_of_the_count_when_back() {
    let ours = ours();
    let mut table = Table::started(config(), [&ours, &ours]);
    let token = table.token(BOB);
    table.stands(ANN);
    table.pass(1_000);
    assert!(table.counts(ANN).is_empty());
    table.core.on_disconnect(BOB, table.now);
    table.pass(1_000);
    assert_eq!(table.counts(ANN), [OPENING_HOLD_MS]);
    table.core.on_connect(BOB + 10, table.now);
    table.send(BOB + 10, hello("Bob", Some(token), &ours));
    let left = table.counts(BOB + 10);
    assert!(matches!(left[..], [ms] if about(ms.into(), 2_000)), "{left:?}");
    let took = table.first_tick_after();
    assert!(about(took, 2_000 + TICK_MS), "{took} ms: the count goes on");
}

/// A client hangs up on a message it does not know, and one that knows nothing of the count does
/// not say when its battlefield stands.
#[test]
fn a_client_on_another_build_gets_no_opening_count() {
    let other = "0.1.0+0ddba11";
    let mut table = Table::started(config(), [other, other]);
    let took = table.first_tick_after();
    assert!(about(took, TICK_MS), "{took} ms: as before");
    assert!(table.counts(ANN).is_empty() && table.counts(BOB).is_empty());
}

#[test]
fn a_rematch_counts_again_and_a_promoted_host_does_not_hold() {
    let ours = ours();
    let mut table = Table::started(config(), [&ours, &ours]);
    for conn in [ANN, BOB] {
        table.stands(conn);
    }
    table.first_tick_after();
    let seed = ServerSeed {
        lobby: table.core.lobby(),
        seat_digests: Vec::new(),
        tick: 1,
        state_hash: 7,
        snapshot_bytes: vec![1],
        history: table.core.history().to_vec(),
    };
    let mut next = Table::of(SessionCore::from_seed(config(), PrivateEloStore::in_memory(), seed, 0));
    next.pass(300);
    assert!(next.core.current_tick() > 1, "the match goes on at once");

    for conn in [ANN, BOB] {
        table.send(conn, NetMsg::ReportResult { winning_team: 0 });
    }
    table.send(ANN, NetMsg::RequestRematch { swap_sides: false });
    table.start();
    table.pass(1_000);
    assert_eq!(table.core.current_tick(), 0);
    for conn in [ANN, BOB] {
        table.stands(conn);
    }
    table.first_tick_after();
    assert_eq!(table.counts(BOB), [OPENING_HOLD_MS; 2]);
}

/// A pause during the count stops the match, not the count.
#[test]
fn a_pause_in_the_opening_holds_the_first_tick() {
    let ours = ours();
    let mut table = Table::started(config(), [&ours, &ours]);
    for conn in [ANN, BOB] {
        table.stands(conn);
    }
    table.pass(500);
    table.send(ANN, NetMsg::TacticalPause { paused: true, by: 1 });
    table.send(BOB, NetMsg::TacticalPause { paused: true, by: 2 });
    table.pass(10_000);
    assert_eq!(table.core.current_tick(), 0);
    table.send(ANN, NetMsg::TacticalPause { paused: false, by: 1 });
    table.send(BOB, NetMsg::TacticalPause { paused: false, by: 2 });
    let took = table.first_tick_after();
    assert!(about(took, TICK_MS), "{took} ms");
}
