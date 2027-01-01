//! Back into a running match after a crash or a quit.
//!
//! While a `poz2-server` session's match runs, the seat's reconnect token is kept in
//! `session_rejoin.json` in the POZ2 data folder; the LAN lobby keeps its own in
//! `last_rejoin.json`. The main menu offers the newer one for [`OFFER_SECS`] after the match
//! was last seen, and one click takes the seat back. The end of the match, a refused token
//! or the player's own Dismiss removes it.

use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::TryRecvError;
use std::time::{Duration, Instant};

use poz2_net::{GamePeer, NetMsg, PeerConfig, PeerEvent, RejectKind, SessionLobby, SessionPhase};

use super::online::{OnlineState, Pending, join_p2p};
use super::*;
use crate::chat_ping::ChatState;
use crate::{SessionEffects, SessionPeerBridge, SimPoseInterpolation, SimResource, StepSinks};

/// A match last seen this long ago is over.
const OFFER_SECS: u64 = 3 * 60 * 60;
/// The saved time moves on this often while the match runs.
const REFRESH_SECS: u64 = 60;
/// How long the server may take to let the player back in.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(12);
/// How often the menu asks whether the match's host still answers.
const PROBE_EVERY: Duration = Duration::from_secs(15);
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// A session seat to reclaim. The token opens it to anyone, so this type is never printed.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct SavedSessionSeat {
    pub addr: String,
    pub player_name: String,
    pub token: u64,
    pub session_id: u64,
    pub map: String,
    pub mode: String,
    pub saved_unix: u64,
}

/// Whether the match's host answered lately.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum HostAnswer {
    #[default]
    Unknown,
    Yes,
    No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OfferKind {
    Session,
    Lan,
}

/// What the main menu's banner offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RejoinOffer {
    pub kind: OfferKind,
    pub line: String,
}

#[derive(Resource, Default)]
pub(crate) struct RejoinState {
    session: Option<SavedSessionSeat>,
    /// `session_rejoin.json`; `None` keeps the seat in memory only (unit tests).
    path: Option<PathBuf>,
    /// When the LAN match was last seen.
    lan_seen: Option<u64>,
    answer: HostAnswer,
    probe: Option<Pending<bool>>,
    probed_at: Option<Instant>,
    dialing: Option<Pending<Result<GamePeer, String>>>,
    /// Connected, waiting for the server's Welcome.
    peer: Option<(Mutex<GamePeer>, Instant)>,
    /// What arrived with the Welcome, for once the world stands.
    held: Vec<PeerEvent>,
    /// A LAN or room-code rejoin is on its way through the lobby.
    joining: bool,
    pub status: String,
}

fn session_rejoin_path() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    poz2_vfs::poz2_data_file("session_rejoin.json")
}

/// Write a file only this user may read: whoever has the token has the seat.
fn write_private(path: &Path, body: &str) -> std::io::Result<()> {
    use std::io::Write;
    let _ = std::fs::remove_file(path); // an old file would keep its old permissions
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(body.as_bytes())
}

fn modified_unix(path: &Path) -> Option<u64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(modified.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs())
}

impl RejoinState {
    /// The seats a former run left on disk.
    pub fn load() -> Self {
        let path = session_rejoin_path();
        let session = path
            .as_deref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|text| serde_json::from_str(&text).ok());
        Self { session, path, lan_seen: rejoin_file_path().as_deref().and_then(modified_unix), ..Self::default() }
    }

    fn store(&self) {
        let (Some(path), Some(seat)) = (&self.path, &self.session) else { return };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(body) = serde_json::to_string_pretty(seat) {
            let _ = write_private(path, &body);
        }
    }

    fn forget_session(&mut self) {
        if self.session.take().is_some()
            && let Some(path) = &self.path
        {
            let _ = std::fs::remove_file(path);
        }
        self.answer = HostAnswer::Unknown;
    }

    fn forget_lan(&mut self, lobby: &mut LobbyState) {
        self.lan_seen = None;
        if lobby.saved_rejoin.take().is_some()
            && let Some(path) = rejoin_file_path()
        {
            let _ = std::fs::remove_file(path);
        }
        self.answer = HostAnswer::Unknown;
    }

    pub fn busy(&self) -> bool {
        self.dialing.is_some() || self.peer.is_some()
    }

    fn offered(&self, lobby: &LobbyState, now: u64) -> Option<OfferKind> {
        let fresh = |seen: u64| now.saturating_sub(seen) < OFFER_SECS;
        let session = self.session.as_ref().map(|s| s.saved_unix).filter(|&t| fresh(t));
        let lan = lobby.saved_rejoin.as_ref().and(self.lan_seen).filter(|&t| fresh(t));
        match (session, lan) {
            (None, None) => None,
            (Some(s), Some(l)) if l > s => Some(OfferKind::Lan),
            (None, Some(_)) => Some(OfferKind::Lan),
            _ => Some(OfferKind::Session),
        }
    }

    /// The banner for the match the player can go back to, if any.
    pub fn offer(&self, lobby: &LobbyState, now: u64) -> Option<RejoinOffer> {
        let kind = self.offered(lobby, now)?;
        let (what, seen) = match kind {
            OfferKind::Session => {
                let seat = self.session.as_ref()?;
                (format!("{} on {}", seat.mode, map_name(&lobby.catalog, &seat.map)), seat.saved_unix)
            }
            OfferKind::Lan => {
                let saved = lobby.saved_rejoin.as_ref()?;
                let stem = saved.map_path.rsplit(['/', '\\']).next().unwrap_or_default();
                (map_name(&lobby.catalog, stem.trim_end_matches(".sgb")), self.lan_seen?)
            }
        };
        let minutes = now.saturating_sub(seen) / 60;
        let when = if minutes == 0 { "just now".to_string() } else { format!("{minutes} min ago") };
        let host = match self.answer {
            HostAnswer::Yes => "the host is online",
            HostAnswer::No => "the host does not answer right now",
            HostAnswer::Unknown => "your seat is held for you",
        };
        Some(RejoinOffer { kind, line: format!("{what}  |  left {when}  |  {host}") })
    }

    /// The player is done with that match.
    pub fn dismiss(&mut self, lobby: &mut LobbyState, now: u64) {
        match self.offered(lobby, now) {
            Some(OfferKind::Session) => self.forget_session(),
            Some(OfferKind::Lan) => self.forget_lan(lobby),
            None => {}
        }
        self.status.clear();
    }

    /// One click back into the offered match.
    pub fn start(&mut self, lobby: &mut LobbyState, online: &mut OnlineState, now: u64) {
        if self.busy() {
            return;
        }
        match self.offered(lobby, now) {
            Some(OfferKind::Session) => {
                let Some(seat) = self.session.clone() else { return };
                self.status = format!("Rejoining {} on {}...", seat.mode, map_name(&lobby.catalog, &seat.map));
                let (tx, rx) = std::sync::mpsc::channel();
                let (stats_hash, pubkey_hex) = (lobby.stats_hash.clone(), lobby.player_key());
                let spawned = std::thread::Builder::new().name("poz2-rejoin".into()).spawn(move || {
                    let cfg = PeerConfig {
                        name: seat.player_name,
                        reconnect_token: Some(seat.token),
                        failover_listen: Some("0.0.0.0:0".to_string()),
                        stats_hash,
                        pubkey_hex,
                        room_id: Some(poz2_net::room_id_of(seat.session_id)),
                        ..PeerConfig::default()
                    };
                    let _ = tx.send(GamePeer::connect(&seat.addr, cfg).map_err(|err| format!("{err:#}")));
                });
                match spawned {
                    Ok(_) => self.dialing = Some(Pending::new(rx)),
                    Err(err) => self.status = format!("Could not dial: {err}"),
                }
            }
            Some(OfferKind::Lan) => {
                let Some(saved) = lobby.saved_rejoin.clone() else { return };
                lobby.join_refusal = None;
                self.joining = true;
                if super::is_room_code(&saved.addr) {
                    // The room is reached through its tunnel again, then the seat reclaimed.
                    lobby.join_addr.clone_from(&saved.addr);
                    lobby.player_name.clone_from(&saved.player_name);
                    online.p2p_rejoin_token = Some(saved.rejoin_token);
                    join_p2p(online, lobby, || None);
                    self.status.clone_from(&online.p2p_status);
                } else {
                    rejoin_last(lobby);
                    self.status.clone_from(&lobby.status_text);
                }
            }
            None => {}
        }
    }

    /// Ask now and then whether the offered match's host is there.
    fn poll_probe(&mut self, lobby: &LobbyState, now: u64) {
        if let Some(rx) = &self.probe {
            match rx.try_recv() {
                Ok(yes) => {
                    self.answer = if yes { HostAnswer::Yes } else { HostAnswer::No };
                    self.probe = None;
                }
                Err(TryRecvError::Disconnected) => self.probe = None,
                Err(TryRecvError::Empty) => {}
            }
            return;
        }
        if self.probed_at.is_some_and(|at| at.elapsed() < PROBE_EVERY) {
            return;
        }
        let addr = match self.offered(lobby, now) {
            Some(OfferKind::Session) => self.session.as_ref().map(|s| s.addr.clone()),
            Some(OfferKind::Lan) => lobby.saved_rejoin.as_ref().map(|s| s.addr.clone()),
            None => None,
        };
        let Some(addr) = addr.filter(|a| !super::is_room_code(a)) else { return };
        self.probed_at = Some(Instant::now());
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("poz2-rejoin-probe".into()).spawn(move || {
            let answered = addr
                .to_socket_addrs()
                .is_ok_and(|mut all| all.any(|a| TcpStream::connect_timeout(&a, PROBE_TIMEOUT).is_ok()));
            let _ = tx.send(answered);
        });
        if spawned.is_ok() {
            self.probe = Some(Pending::new(rx));
        }
    }
}

/// Keep the running match's seat on disk, and take it off once the match is decided.
pub(crate) fn remember_live_match(
    mut rejoin: ResMut<RejoinState>,
    mut lobby: ResMut<LobbyState>,
    bridge: Res<SessionPeerBridge>,
    sim: Res<SimResource>,
) {
    let decided = sim.world.winner_team.is_some();
    let now = unix_now();
    if matches!(sim.active_net, NetMode::Client { .. }) {
        if decided {
            if rejoin.lan_seen.is_some() || lobby.saved_rejoin.is_some() {
                rejoin.forget_lan(&mut lobby);
            }
        } else if rejoin.lan_seen.is_none_or(|seen| now.saturating_sub(seen) >= REFRESH_SECS)
            && let Some(saved) = &lobby.saved_rejoin
        {
            // Rewriting the file moves its date, which is when the match was last seen.
            let _ = store_saved_rejoin(saved);
            rejoin.lan_seen = Some(now);
        }
    }
    let Some(peer) = bridge.peer.as_ref().filter(|_| bridge.world_ready) else { return };
    let peer = peer.lock().unwrap_or_else(|poison| poison.into_inner());
    let over = decided || peer.lobby().is_some_and(|l| l.phase == SessionPhase::Finished);
    if over {
        if rejoin.session.is_some() {
            rejoin.forget_session();
        }
        return;
    }
    // A self-hosted match dies with this program: there is nothing to come back to.
    if peer.hosted().is_some() || peer.player_id().is_none() {
        return;
    }
    let (Some(token), Some(session_id), Some(session)) = (peer.reconnect_token(), peer.session_id(), peer.lobby())
    else {
        return;
    };
    let current = rejoin.session.as_ref().is_some_and(|s| {
        s.token == token && s.addr == peer.host_addr() && now.saturating_sub(s.saved_unix) < REFRESH_SECS
    });
    if !current {
        rejoin.session = Some(SavedSessionSeat {
            addr: peer.host_addr().to_string(),
            player_name: lobby.player_name.clone(),
            token,
            session_id,
            map: session.map.clone().unwrap_or_default(),
            mode: session.team_size.label().to_string(),
            saved_unix: now,
        });
        rejoin.store();
    }
}

/// Finish a rejoin in the background: once the server says Welcome, the peer goes to the
/// session bridge and the match launches like any other session's.
pub(crate) fn drive_rejoin(
    mut rejoin: ResMut<RejoinState>,
    mut lobby: ResMut<LobbyState>,
    mut bridge: ResMut<SessionPeerBridge>,
) {
    let rejoin = &mut *rejoin;
    if lobby.open && !bridge.is_attached() {
        rejoin.poll_probe(&lobby, unix_now());
    }
    if rejoin.joining {
        if let Some(why) = &lobby.join_refusal {
            rejoin.status = format!("Could not rejoin: {why}");
            rejoin.joining = false;
        } else if matches!(&lobby.net, NetMode::Client { client, .. } if client.has_joined()) {
            rejoin.status.clear();
            rejoin.joining = false;
        }
    }
    if let Some(rx) = &rejoin.dialing {
        match rx.try_recv() {
            Ok(Ok(peer)) => {
                rejoin.dialing = None;
                rejoin.held.clear();
                rejoin.peer = Some((Mutex::new(peer), Instant::now()));
            }
            Ok(Err(err)) => {
                rejoin.dialing = None;
                rejoin.answer = HostAnswer::No;
                rejoin.status = format!("The match's host did not answer: {err}");
            }
            Err(TryRecvError::Disconnected) => rejoin.dialing = None,
            Err(TryRecvError::Empty) => {}
        }
    }
    let Some((peer, since)) = &mut rejoin.peer else { return };
    let events = peer.get_mut().unwrap_or_else(|poison| poison.into_inner()).poll();
    let mut welcome: Option<SessionLobby> = None;
    for event in events {
        match event {
            PeerEvent::Net(NetMsg::Welcome { lobby, .. }) => welcome = Some(lobby),
            PeerEvent::Net(NetMsg::Error { message }) if welcome.is_none() => {
                rejoin.status = format!("Could not rejoin: {message}");
                rejoin.peer = None;
                rejoin.held.clear();
                // The seat or the whole room is gone; a build mismatch, say, can still be put right.
                if message.contains("unknown reconnect token") || RejectKind::of(&message) == RejectKind::Closed {
                    rejoin.forget_session();
                    rejoin.status = "That match is over.".into();
                }
                return;
            }
            PeerEvent::Disconnected { reason } => {
                rejoin.status = format!("Could not rejoin: {reason}");
                rejoin.peer = None;
                rejoin.held.clear();
                return;
            }
            event if welcome.is_some() => rejoin.held.push(event),
            _ => {}
        }
    }
    let Some(session) = welcome else {
        if since.elapsed() > ANSWER_TIMEOUT {
            rejoin.peer = None;
            rejoin.status = "The match's host did not let you back in.".into();
        }
        return;
    };
    let Some((peer, _)) = rejoin.peer.take() else { return };
    let peer = peer.into_inner().unwrap_or_else(|poison| poison.into_inner());
    if session.phase == SessionPhase::Finished {
        rejoin.held.clear();
        rejoin.forget_session();
        rejoin.status = "That match is over.".into();
        return;
    }
    rejoin.status.clear();
    let seat = peer.player_id();
    bridge.detach();
    bridge.auto_ready = !session.is_automatch;
    bridge.auto_start = None;
    bridge.attach(peer);
    bridge.set_lobby(session.clone());
    if session.phase == SessionPhase::InMatch {
        // What `MatchStart` does for a fresh match; the server's snapshot then brings the
        // new world to the present.
        match crate::session_launch_request(&session, seat, &lobby) {
            Ok(request) => {
                bridge.awaiting_launch = true;
                bridge.net_paused = session.paused;
                lobby.net = NetMode::Offline;
                lobby.pending_launch = Some(LaunchMatchRequest { rejoined: true, ..request });
            }
            Err(why) => {
                bridge.detach();
                rejoin.held.clear();
                rejoin.status = format!("Could not rejoin: {why}");
            }
        }
    }
}

/// Hand the bridge what arrived together with the Welcome, now that the world stands.
#[allow(clippy::too_many_arguments)]
pub(crate) fn feed_held_events(
    mut rejoin: ResMut<RejoinState>,
    mut bridge: ResMut<SessionPeerBridge>,
    mut sim: ResMut<SimResource>,
    mut interp: ResMut<SimPoseInterpolation>,
    mut chat: ResMut<ChatState>,
) {
    if rejoin.held.is_empty() || bridge.awaiting_launch || rejoin.peer.is_some() {
        return;
    }
    let events = std::mem::take(&mut rejoin.held);
    let Some(peer) = bridge.peer.take() else { return };
    let mut peer = peer.into_inner().unwrap_or_else(|poison| poison.into_inner());
    let sim = &mut *sim;
    let mut fx = SessionEffects::default();
    let mut sinks = StepSinks::default();
    // The launch just loaded this scenario, water table and all.
    let mut ensure_water = |_: &poz2_map::ScenarioMap| {};
    bridge.receive(&mut peer, &mut sim.world, &mut sim.accumulator, 0.0, events, &mut sinks, &mut ensure_water, &mut fx);
    bridge.peer = Some(Mutex::new(peer));
    if fx.world_replaced {
        interp.reset();
    }
    if let Some(paused) = fx.paused {
        sim.paused = paused;
    }
    for note in fx.notes {
        chat.push_incoming("SYSTEM".to_string(), note, false);
    }
}

#[cfg(test)]
pub(crate) mod tests_support {
    use super::*;

    /// A session match left a minute ago.
    pub(crate) fn offered(mode: &str, map: &str) -> RejoinState {
        let session = SavedSessionSeat {
            addr: "127.0.0.1:9".into(),
            player_name: "Ann".into(),
            token: 5,
            session_id: 1,
            map: map.into(),
            mode: mode.into(),
            saved_unix: unix_now() - 60,
        };
        RejoinState { session: Some(session), ..RejoinState::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use poz2_net::{PrivateEloStore, SessionConfig, SessionHub, TeamSize};

    const NOW: u64 = 1_800_000_000;

    fn seat(addr: &str, token: u64, saved_unix: u64) -> SavedSessionSeat {
        SavedSessionSeat {
            addr: addr.into(),
            player_name: "Ann".into(),
            token,
            session_id: 1,
            map: "4p_semois".into(),
            mode: "1v1".into(),
            saved_unix,
        }
    }

    fn lobby() -> LobbyState {
        LobbyState::new(Vec::new(), "maps/test.sgb", true)
    }

    #[test]
    fn the_banner_offers_the_newest_live_seat_until_it_is_stale_or_dismissed() {
        let mut state = lobby();
        let mut rejoin = RejoinState::default();
        assert_eq!(rejoin.offer(&state, NOW), None, "no token, no banner");

        rejoin.session = Some(seat("127.0.0.1:7777", 5, NOW - 120));
        let offer = rejoin.offer(&state, NOW).unwrap();
        assert_eq!(offer.kind, OfferKind::Session);
        assert!(offer.line.starts_with("1v1 on ") && offer.line.contains("left 2 min ago"), "{}", offer.line);
        assert_eq!(rejoin.offer(&state, NOW + OFFER_SECS), None, "hours later the match is over");

        state.saved_rejoin = Some(SavedRejoinInfo {
            addr: "127.0.0.1:17777".into(),
            player_name: "Ann".into(),
            rejoin_token: "t".into(),
            map_path: "data/scenarios/mp/2p_langres/2p_langres.sgb".into(),
        });
        rejoin.lan_seen = Some(NOW - 60);
        assert_eq!(rejoin.offer(&state, NOW).unwrap().kind, OfferKind::Lan, "the newer match wins");
        rejoin.dismiss(&mut state, NOW);
        assert_eq!(rejoin.offer(&state, NOW).unwrap().kind, OfferKind::Session);
        rejoin.dismiss(&mut state, NOW);
        assert_eq!(rejoin.offer(&state, NOW), None);
    }

    #[test]
    fn the_saved_seat_survives_a_restart_and_is_deleted_when_forgotten() {
        let dir = std::env::temp_dir().join(format!("poz2-rejoin-{}", std::process::id()));
        let path = dir.join("session_rejoin.json");
        let mut rejoin = RejoinState { path: Some(path.clone()), ..RejoinState::default() };
        rejoin.session = Some(seat("127.0.0.1:7777", u64::MAX, NOW));
        rejoin.store();
        let back: SavedSessionSeat = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(back == *rejoin.session.as_ref().unwrap(), "every bit of the token comes back");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "nobody else reads the token");
        }
        rejoin.forget_session();
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    fn poll_until(peer: &mut GamePeer, mut done: impl FnMut(&GamePeer) -> bool) {
        let start = Instant::now();
        while !done(peer) {
            assert!(start.elapsed() < Duration::from_secs(20), "timed out");
            peer.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn rejoin_world(saved: SavedSessionSeat) -> (World, Schedule) {
        let mut world = World::new();
        world.insert_resource(lobby());
        world.init_resource::<SessionPeerBridge>();
        world.insert_resource(RejoinState { session: Some(saved), ..RejoinState::default() });
        let mut schedule = Schedule::default();
        schedule.add_systems(drive_rejoin);
        (world, schedule)
    }

    fn click_rejoin(world: &mut World) {
        world.resource_scope(|world, mut rejoin: Mut<RejoinState>| {
            let mut online = OnlineState::default();
            rejoin.start(&mut world.resource_mut::<LobbyState>(), &mut online, unix_now());
        });
    }

    /// A player whose program died mid-match gets the seat, army and launch back from the
    /// saved token alone, from a server with other rooms on the same port; a token the server does
    /// not know is thrown away, and so is the seat in a room that is gone.
    #[test]
    fn one_click_reclaims_the_seat_of_a_running_match() {
        let cfg =
            SessionConfig { team_size: TeamSize::OneVOne, tick_hz: 0, start_countdown_ms: 0, ..SessionConfig::default() };
        let hub = SessionHub::bind("127.0.0.1:0").unwrap();
        let server = hub.open(cfg.clone(), PrivateEloStore::in_memory()).unwrap();
        let addr = server.local_addr().to_string();
        let seat = |token| SavedSessionSeat { session_id: server.session_id(), ..seat(&addr, token, unix_now()) };
        let join = |name: &str| {
            let mut peer = GamePeer::connect(&addr, PeerConfig { name: name.into(), ..PeerConfig::default() }).unwrap();
            poll_until(&mut peer, |p| p.player_id().is_some());
            peer
        };
        let mut ann = join("Ann");
        let mut bob = join("Bob");
        ann.send(NetMsg::ForceStart).unwrap();
        poll_until(&mut bob, |p| p.lobby().is_some_and(|l| l.phase == SessionPhase::InMatch));
        let (me, token) = (bob.player_id(), bob.reconnect_token().unwrap());
        drop(bob);
        let _next = hub.open(cfg, PrivateEloStore::in_memory()).unwrap();

        let (mut world, mut schedule) = rejoin_world(seat(token));
        click_rejoin(&mut world);
        let start = Instant::now();
        while world.resource::<LobbyState>().pending_launch.is_none() {
            assert!(start.elapsed() < Duration::from_secs(20), "{}", world.resource::<RejoinState>().status);
            schedule.run(&mut world);
            std::thread::sleep(Duration::from_millis(5));
        }
        let bridge = world.resource::<SessionPeerBridge>();
        assert!(bridge.is_attached() && bridge.awaiting_launch, "the launch belongs to the session");
        let launch = world.resource::<LobbyState>().pending_launch.clone().unwrap();
        assert_eq!(Some(launch.local_player_id), me);
        assert_eq!(launch.lobby.slots.len(), 2);
        assert!(!world.resource::<RejoinState>().busy());

        let lost = SavedSessionSeat { session_id: server.session_id() ^ 1, ..seat(token) };
        for over in [seat(token ^ 1), lost] {
            let (mut world, mut schedule) = rejoin_world(over);
            click_rejoin(&mut world);
            let start = Instant::now();
            while world.resource::<RejoinState>().session.is_some() {
                assert!(start.elapsed() < Duration::from_secs(20), "{}", world.resource::<RejoinState>().status);
                schedule.run(&mut world);
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(world.resource::<RejoinState>().status, "That match is over.");
            assert!(world.resource::<LobbyState>().pending_launch.is_none());
        }
    }
}
