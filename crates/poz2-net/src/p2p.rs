//! Milestone 78 (BUG-440): zero-port-forward P2P play over `iroh`.
//!
//! `iroh` dials endpoints by public key over QUIC. It punches through NAT and CGNAT with UDP
//! hole punching and falls back to a public relay when no direct path exists, so neither the
//! host nor the guests forward a port and no POZ2 server is involved.
//!
//! The lockstep protocol itself is untouched: a [`P2pTunnelHost`] carries every guest
//! connection as one `iroh` bidirectional stream into the ordinary [`crate::NetHost`] (or
//! [`crate::GameServer`]) listening on loopback, and a [`P2pTunnelGuest`] offers a loopback
//! port that [`crate::NetClient`] (or [`crate::GamePeer`]) dials as if the host were on the
//! LAN. Frames, rejoin tokens, ping and the version handshake work exactly as they do over
//! TCP, and the LAN and dedicated-server modes do not change at all.
//!
//! A tunnel takes the game's TCP connection before it knows whether it can carry it. When it
//! cannot (the room behind it is gone, the host does not answer any more), it says so in a
//! [`crate::ServerMsg::Error`] frame of its own before it closes, so the player is told instead
//! of waiting for a lobby.
//!
//! Each tunnel runs its own small tokio runtime on background threads, so the Bevy frame
//! loop never blocks on it.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use anyhow::{Context, anyhow};
use iroh::endpoint::{Connection, presets};
use iroh::{Endpoint, EndpointAddr, PublicKey, RelayMode, RelayUrl, TransportAddr};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Runtime;

use crate::protocol::{NetMessage, ServerMsg, to_payload, write_frame};
use crate::room_code::RoomCode;

/// ALPN of the POZ2 lockstep tunnel; a peer speaking anything else is refused.
pub const P2P_ALPN: &[u8] = b"poz2/lockstep-tunnel/1";

/// How long a host waits for its home relay before it prints a code without one.
const ONLINE_WAIT: Duration = Duration::from_secs(6);

/// How long a guest tries to reach a host.
pub const P2P_CONNECT_TIMEOUT: Duration = Duration::from_secs(25);

/// How long a guest whose connection died tries to reach the host again per rejoin attempt.
const P2P_REDIAL_TIMEOUT: Duration = Duration::from_secs(10);

/// What a guest reads when the host's machine is there but its lobby is not.
const ROOM_GONE: &str = "room closed: the host's machine answered, but its room is not open any more";
/// What a guest reads when the host's machine is not there any more.
const HOST_GONE: &str = "host unreachable: the P2P connection to the host is gone and could not be made again";

/// Which network an endpoint uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum P2pNetwork {
    /// Public relays and address lookup (n0's servers): the real thing.
    Internet,
    /// Loopback only, no relay and no lookup: tests and offline checks.
    Loopback,
}

/// What a tunnel knows about its peers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct P2pStats {
    /// `iroh` connections up (guests for a host, `1` for a connected guest).
    pub connections: usize,
    /// Lockstep streams carried so far (a rejoin opens a fresh one).
    pub streams: usize,
}

#[derive(Default)]
struct Counters {
    connections: AtomicUsize,
    streams: AtomicUsize,
}

impl Counters {
    fn stats(&self) -> P2pStats {
        P2pStats {
            connections: self.connections.load(Ordering::SeqCst),
            streams: self.streams.load(Ordering::SeqCst),
        }
    }
}

fn runtime(name: &str) -> anyhow::Result<Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name(name)
        .enable_all()
        .build()
        .context("start the P2P runtime")
}

async fn bind_endpoint(network: P2pNetwork, alpns: Vec<Vec<u8>>) -> anyhow::Result<Endpoint> {
    let builder = match network {
        P2pNetwork::Internet => Endpoint::builder(presets::N0),
        P2pNetwork::Loopback => Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Disabled)
            .clear_ip_transports()
            .bind_addr("127.0.0.1:0")
            .map_err(|err| anyhow!("loopback bind address: {err}"))?,
    };
    builder
        .alpns(alpns)
        .bind()
        .await
        .map_err(|err| anyhow!("could not open the P2P endpoint: {err}"))
}

fn close_runtime(rt: Option<Runtime>, endpoint: &Endpoint) {
    if let Some(rt) = rt {
        let endpoint = endpoint.clone();
        rt.block_on(async move {
            let _ = tokio::time::timeout(Duration::from_millis(600), endpoint.close()).await;
        });
        rt.shutdown_timeout(Duration::from_millis(300));
    }
}

/// Copy bytes both ways between a TCP socket and an `iroh` stream until either side ends.
async fn splice(
    tcp: TcpStream,
    send: iroh::endpoint::SendStream,
    recv: iroh::endpoint::RecvStream,
) {
    let _ = tcp.set_nodelay(true);
    let mut quic = tokio::io::join(recv, send);
    let mut tcp = tcp;
    let _ = tokio::io::copy_bidirectional(&mut tcp, &mut quic).await;
}

/// One frame that tells a player why there is no lobby. [`crate::GamePeer`] reads it as well as
/// [`crate::NetClient`].
fn refusal(message: &str) -> Vec<u8> {
    let mut frame = Vec::new();
    if let Ok(payload) = to_payload(&NetMessage::Server(ServerMsg::Error { message: message.to_string() })) {
        let _ = write_frame(&mut frame, &payload);
    }
    frame
}

/// Tell the game on this machine why its connection goes nowhere, and hang up once it has.
async fn refuse_tcp(mut tcp: TcpStream, message: &str) {
    if tcp.write_all(&refusal(message)).await.is_err() || tcp.shutdown().await.is_err() {
        return;
    }
    // Closing with the game's hello unread would reset the line and lose the message.
    let mut sink = [0u8; 4096];
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        while tcp.read(&mut sink).await.is_ok_and(|n| n > 0) {}
    })
    .await;
}

// ---------------------------------------------------------------------------------------
// Host
// ---------------------------------------------------------------------------------------

/// A P2P host: an `iroh` endpoint whose every incoming stream is spliced into a lockstep
/// host listening on `target` (normally `127.0.0.1:<port>` of a [`crate::NetHost`]).
///
/// Dropping it closes the endpoint; guests then see the host leave, as on the LAN.
#[must_use]
pub struct P2pTunnelHost {
    rt: Option<Runtime>,
    endpoint: Endpoint,
    code: RoomCode,
    counters: Arc<Counters>,
}

impl P2pTunnelHost {
    /// Open an endpoint, wait briefly for its relay, and start forwarding to `target`.
    pub fn start(target: SocketAddr, network: P2pNetwork) -> anyhow::Result<Self> {
        let rt = runtime("poz2-p2p-host")?;
        let counters = Arc::new(Counters::default());
        let endpoint = rt.block_on(async {
            let endpoint = bind_endpoint(network, vec![P2P_ALPN.to_vec()]).await?;
            if network == P2pNetwork::Internet {
                // Without a relay the code still works on a LAN or an open NAT.
                let _ = tokio::time::timeout(ONLINE_WAIT, endpoint.online()).await;
            }
            anyhow::Ok(endpoint)
        })?;
        let code = room_code_of(&endpoint.addr(), network);
        let accept_endpoint = endpoint.clone();
        let accept_counters = Arc::clone(&counters);
        rt.spawn(async move {
            while let Some(incoming) = accept_endpoint.accept().await {
                let counters = Arc::clone(&accept_counters);
                tokio::spawn(async move {
                    let Ok(accepting) = incoming.accept() else {
                        return;
                    };
                    let Ok(conn) = accepting.await else {
                        return;
                    };
                    serve_guest(conn, target, counters).await;
                });
            }
        });
        Ok(Self {
            rt: Some(rt),
            endpoint,
            code,
            counters,
        })
    }

    /// The code guests paste into **Join Room Code**.
    pub fn room_code(&self) -> String {
        self.code.encode()
    }

    /// The decoded form of [`Self::room_code`].
    pub fn code(&self) -> &RoomCode {
        &self.code
    }

    /// Whether the code carries a relay (the fallback that works behind any NAT).
    pub fn has_relay(&self) -> bool {
        self.code.relay_url.is_some()
    }

    pub fn stats(&self) -> P2pStats {
        self.counters.stats()
    }
}

impl Drop for P2pTunnelHost {
    fn drop(&mut self) {
        close_runtime(self.rt.take(), &self.endpoint);
    }
}

async fn serve_guest(conn: Connection, target: SocketAddr, counters: Arc<Counters>) {
    counters.connections.fetch_add(1, Ordering::SeqCst);
    while let Ok((send, recv)) = conn.accept_bi().await {
        counters.streams.fetch_add(1, Ordering::SeqCst);
        tokio::spawn(async move {
            match TcpStream::connect(target).await {
                Ok(tcp) => splice(tcp, send, recv).await,
                Err(_) => {
                    let mut send = send;
                    let _ = send.write_all(&refusal(ROOM_GONE)).await;
                    let _ = send.finish();
                    // The stream has to live until the guest has read the words.
                    let _ = tokio::time::timeout(Duration::from_secs(5), send.stopped()).await;
                }
            }
        });
    }
    counters.connections.fetch_sub(1, Ordering::SeqCst);
}

/// The room code for `addr`. A loopback endpoint names `127.0.0.1` for its bound port.
fn room_code_of(addr: &EndpointAddr, network: P2pNetwork) -> RoomCode {
    let mut addrs: Vec<SocketAddr> = addr.ip_addrs().copied().collect();
    if network == P2pNetwork::Loopback {
        addrs = addrs
            .into_iter()
            .map(|a| {
                if a.ip().is_unspecified() {
                    SocketAddr::from(([127, 0, 0, 1], a.port()))
                } else {
                    a
                }
            })
            .filter(|a| a.is_ipv4())
            .collect();
    }
    // IPv4 first: it is what most home routers punch.
    addrs.sort_by_key(|a| (a.is_ipv6(), *a));
    addrs.dedup();
    RoomCode {
        endpoint_id: *addr.id.as_bytes(),
        relay_url: addr.relay_urls().next().map(ToString::to_string),
        addrs,
    }
}

fn endpoint_addr_of(code: &RoomCode) -> anyhow::Result<EndpointAddr> {
    let id = PublicKey::from_bytes(&code.endpoint_id)
        .map_err(|err| anyhow!("the room code's host key is invalid: {err}"))?;
    let mut addrs: Vec<TransportAddr> = code.addrs.iter().copied().map(TransportAddr::Ip).collect();
    if let Some(relay) = &code.relay_url {
        let url: RelayUrl = relay
            .parse()
            .map_err(|err| anyhow!("the room code's relay address is invalid: {err}"))?;
        addrs.push(TransportAddr::Relay(url));
    }
    Ok(EndpointAddr::from_parts(id, addrs))
}

// ---------------------------------------------------------------------------------------
// Guest
// ---------------------------------------------------------------------------------------

/// A P2P guest: one `iroh` connection to the host, offered on a loopback port. Every TCP
/// connection to [`Self::local_addr`] becomes a fresh stream to the host's lockstep port, so
/// a rejoin after a drop works the same as on the LAN: when the `iroh` connection itself has
/// died, the next TCP connection dials the host again.
#[must_use]
pub struct P2pTunnelGuest {
    rt: Option<Runtime>,
    endpoint: Endpoint,
    conn: Arc<Mutex<Connection>>,
    local_addr: SocketAddr,
    counters: Arc<Counters>,
}

fn current(conn: &Mutex<Connection>) -> Connection {
    conn.lock().unwrap_or_else(|err| err.into_inner()).clone()
}

/// A new stream to the host, over the connection there is or, when that is dead, a new one.
async fn open_stream(
    shared: &Mutex<Connection>,
    endpoint: &Endpoint,
    addr: &EndpointAddr,
    redial: Duration,
    redialing: &tokio::sync::Mutex<()>,
) -> Option<(iroh::endpoint::SendStream, iroh::endpoint::RecvStream)> {
    // The second try is for a connection that died without either side hearing of it.
    for _ in 0..2 {
        let conn = {
            let _turn = redialing.lock().await;
            let conn = current(shared);
            if conn.close_reason().is_none() {
                conn
            } else {
                let fresh = tokio::time::timeout(redial, endpoint.connect(addr.clone(), P2P_ALPN)).await.ok()?.ok()?;
                *shared.lock().unwrap_or_else(|err| err.into_inner()) = fresh.clone();
                fresh
            }
        };
        if let Ok(Ok(stream)) = tokio::time::timeout(redial, conn.open_bi()).await {
            return Some(stream);
        }
        conn.close(1u32.into(), b"no stream");
    }
    None
}

impl P2pTunnelGuest {
    /// Dial the host named by `room_code` (blocks until connected or `timeout`).
    pub fn connect(room_code: &str, network: P2pNetwork, timeout: Duration) -> anyhow::Result<Self> {
        let code = RoomCode::decode(room_code).map_err(|err| anyhow!("bad room code: {err}"))?;
        let addr = endpoint_addr_of(&code)?;
        let rt = runtime("poz2-p2p-guest")?;
        let counters = Arc::new(Counters::default());
        let (endpoint, conn, listener) = rt.block_on(async {
            let endpoint = bind_endpoint(network, Vec::new()).await?;
            let conn = match tokio::time::timeout(timeout, endpoint.connect(addr.clone(), P2P_ALPN)).await {
                Ok(Ok(conn)) => conn,
                Ok(Err(err)) => {
                    endpoint.close().await;
                    return Err(anyhow!("could not reach the host: {err}"));
                }
                Err(_) => {
                    endpoint.close().await;
                    return Err(anyhow!(
                        "no answer from the host within {} s (is the room still open?)",
                        timeout.as_secs()
                    ));
                }
            };
            let listener = TcpListener::bind("127.0.0.1:0")
                .await
                .context("open the local P2P port")?;
            anyhow::Ok((endpoint, conn, listener))
        })?;
        let local_addr = listener.local_addr().context("local P2P port")?;
        let conn = Arc::new(Mutex::new(conn));
        let fwd_conn = Arc::clone(&conn);
        let fwd_endpoint = endpoint.clone();
        let fwd_counters = Arc::clone(&counters);
        let redial = timeout.min(P2P_REDIAL_TIMEOUT);
        // One redial at a time: whoever else finds the line dead waits for it and shares it.
        let redialing = Arc::new(tokio::sync::Mutex::new(()));
        rt.spawn(async move {
            loop {
                let Ok((tcp, _)) = listener.accept().await else {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                };
                // Each connection on its own task: a redial takes seconds, and a player who gave
                // up on it and tries again must not wait behind it.
                let (fwd_conn, endpoint, addr) = (Arc::clone(&fwd_conn), fwd_endpoint.clone(), addr.clone());
                let (counters, redialing) = (Arc::clone(&fwd_counters), Arc::clone(&redialing));
                tokio::spawn(async move {
                    match open_stream(&fwd_conn, &endpoint, &addr, redial, &redialing).await {
                        Some((send, recv)) => {
                            counters.streams.fetch_add(1, Ordering::SeqCst);
                            splice(tcp, send, recv).await;
                        }
                        None => refuse_tcp(tcp, HOST_GONE).await,
                    }
                });
            }
        });
        Ok(Self {
            rt: Some(rt),
            endpoint,
            conn,
            local_addr,
            counters,
        })
    }

    /// The loopback `host:port` to hand to [`crate::NetClient::connect`].
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Whether the `iroh` connection to the host is still up.
    pub fn is_connected(&self) -> bool {
        current(&self.conn).close_reason().is_none()
    }

    pub fn stats(&self) -> P2pStats {
        P2pStats { connections: usize::from(self.is_connected()), ..self.counters.stats() }
    }
}

impl Drop for P2pTunnelGuest {
    fn drop(&mut self) {
        current(&self.conn).close(0u32.into(), b"guest left");
        close_runtime(self.rt.take(), &self.endpoint);
    }
}

#[cfg(test)]
mod tests {
    use std::thread;
    use std::time::Instant;

    use super::*;
    use crate::protocol::{LobbySlot, MatchLobbyConfig, ServerMsg, SlotController, default_ai_level};
    use crate::{HostEvent, NetClient, NetHost, RejectKind};

    const WAIT: Duration = Duration::from_secs(10);

    fn lobby() -> MatchLobbyConfig {
        let seat = |player_id, team, faction: &str, controller| LobbySlot {
            player_id,
            team,
            faction_code: faction.to_string(),
            controller,
            ready: false,
            ai_level: default_ai_level(),
            client_version: String::new(),
            ai_persona: String::new(),
            commanders: Vec::new(),
            bulletins: Vec::new(),
        };
        MatchLobbyConfig {
            match_id: 78,
            map_path: "data/maps/2p_stalingrad".into(),
            seed: 78,
            slots: vec![
                seat(1, 0, "soviet", SlotController::Empty),
                seat(2, 1, "german", SlotController::Empty),
            ],
            started: false,
            rules: poz2_sim::MatchRules::default(),
            host_release: None, active_mods: Vec::new(), mod_set_hash: String::new(), stats_hash: String::new(),
            start_picks: Vec::new(), map_sides_randomized: false, swap_map_sides: false, launch_countdown_ms: None, tuning_mods: Default::default(),
        }
    }

    fn wait_for(client: &NetClient, buf: &mut Vec<ServerMsg>, pred: impl Fn(&ServerMsg) -> bool) -> ServerMsg {
        let start = Instant::now();
        loop {
            if let Some(i) = buf.iter().position(&pred) {
                return buf.remove(i);
            }
            assert!(start.elapsed() < WAIT, "timed out; have {buf:#?}");
            let more = client.poll_messages();
            if more.is_empty() {
                thread::sleep(Duration::from_millis(5));
            }
            buf.extend(more);
        }
    }

    /// BUG-440: a P2P host and guest meet through a room code alone, and the unchanged
    /// lockstep protocol (lobby welcome, lobby sync, orders, sealed ticks) runs over the
    /// `iroh` stream.
    #[test]
    fn m78_p2p_room_code_carries_lobby_and_lockstep_frames() {
        let host = NetHost::bind("127.0.0.1:0", lobby()).expect("bind host");
        let tunnel = P2pTunnelHost::start(host.local_addr().unwrap(), P2pNetwork::Loopback).expect("p2p host");
        let code = tunnel.room_code();
        assert!(RoomCode::looks_like_code(&code), "{code}");
        assert!(!tunnel.code().addrs.is_empty());

        let guest = P2pTunnelGuest::connect(&code, P2pNetwork::Loopback, WAIT).expect("p2p guest");
        assert!(guest.is_connected());
        assert!(guest.local_addr().ip().is_loopback());
        let client = NetClient::connect(&guest.local_addr().to_string(), "Remote", None).expect("client over p2p");

        let mut buf = Vec::new();
        let welcome = wait_for(&client, &mut buf, |m| matches!(m, ServerMsg::Welcome { .. }));
        let ServerMsg::Welcome { assigned_player_id, lobby, .. } = welcome else { unreachable!() };
        assert_eq!(lobby.match_id, 78);

        // The host sees the guest join through the tunnel.
        let start = Instant::now();
        loop {
            let events = host.poll_events();
            if events.iter().any(|e| matches!(e, HostEvent::PlayerJoined { .. })) {
                break;
            }
            assert!(start.elapsed() < WAIT, "host never saw the P2P guest");
            thread::sleep(Duration::from_millis(5));
        }
        assert!(tunnel.stats().connections >= 1);
        assert!(tunnel.stats().streams >= 1);

        // A lobby change reaches the guest.
        host.set_map("data/maps/4p_semois".into(), 2);
        wait_for(&client, &mut buf, |m| {
            matches!(m, ServerMsg::LobbyUpdated { lobby } if lobby.map_path == "data/maps/4p_semois")
        });

        // Lockstep: start, the guest's orders ride the next sealed tick, with its hash.
        host.start_match().expect("start");
        wait_for(&client, &mut buf, |m| matches!(m, ServerMsg::MatchStarted { .. }));
        client
            .send_commands(assigned_player_id, vec![poz2_sim::SimCommand::Retreat { squad_id: 5 }])
            .expect("send orders");
        let start = Instant::now();
        let mut sealed = None;
        let mut next_tick = 0;
        while sealed.is_none() {
            assert!(start.elapsed() < WAIT, "guest orders never reached the host");
            let bundle = host.seal_and_broadcast_tick(next_tick, Some(0xC0E2));
            next_tick += 1;
            if bundle.player_commands.iter().any(|(_, cmds)| !cmds.is_empty()) {
                sealed = Some(bundle);
            } else {
                thread::sleep(Duration::from_millis(10));
            }
        }
        let tick = sealed.unwrap().tick;
        let got = wait_for(&client, &mut buf, |m| matches!(m, ServerMsg::TickAdvance(b) if b.tick == tick));
        let ServerMsg::TickAdvance(bundle) = got else { unreachable!() };
        assert_eq!(bundle.host_state_hash, Some(0xC0E2));
        assert!(bundle.player_commands.iter().any(|(_, cmds)| !cmds.is_empty()));
    }

    /// Milestone 86: after the `iroh` connection itself died, a rejoin through the same local
    /// port dials the host again and gets the match back.
    #[test]
    fn m86_a_rejoin_redials_a_dead_p2p_connection() {
        let host = NetHost::bind("127.0.0.1:0", lobby()).expect("bind host");
        let tunnel = P2pTunnelHost::start(host.local_addr().unwrap(), P2pNetwork::Loopback).expect("p2p host");
        let guest = P2pTunnelGuest::connect(&tunnel.room_code(), P2pNetwork::Loopback, WAIT).expect("p2p guest");
        let addr = guest.local_addr().to_string();
        let client = NetClient::connect(&addr, "Remote", None).expect("client over p2p");
        let mut buf = Vec::new();
        let ServerMsg::Welcome { rejoin_token, assigned_player_id, .. } =
            wait_for(&client, &mut buf, |m| matches!(m, ServerMsg::Welcome { .. }))
        else {
            unreachable!()
        };
        host.start_match().expect("start");
        wait_for(&client, &mut buf, |m| matches!(m, ServerMsg::MatchStarted { .. }));
        for tick in 0..5 {
            host.seal_and_broadcast_tick(tick, Some(tick));
        }

        current(&guest.conn).close(1u32.into(), b"line cut");
        let start = Instant::now();
        while client.is_connected() || guest.is_connected() {
            assert!(start.elapsed() < WAIT, "the client never noticed the cut");
            thread::sleep(Duration::from_millis(5));
        }
        let back = NetClient::connect(&addr, "Remote", Some(rejoin_token)).expect("rejoin over p2p");
        let mut buf = Vec::new();
        let ServerMsg::RejoinCatchup { assigned_player_id: seat, history, .. } =
            wait_for(&back, &mut buf, |m| matches!(m, ServerMsg::RejoinCatchup { .. }))
        else {
            unreachable!()
        };
        assert_eq!(seat, assigned_player_id);
        assert_eq!(history.len(), 5);
        assert!(guest.is_connected());
        assert_eq!(guest.stats().streams, 2);
    }

    /// The refusal reaches the guest's game, and the line closes behind it.
    fn refused(client: &NetClient) -> (RejectKind, String) {
        let ServerMsg::Error { message } =
            wait_for(client, &mut Vec::new(), |m| matches!(m, ServerMsg::Error { .. }))
        else {
            unreachable!()
        };
        let start = Instant::now();
        while client.is_connected() {
            assert!(start.elapsed() < WAIT, "still connected after: {message}");
            thread::sleep(Duration::from_millis(5));
        }
        assert!(!client.has_joined());
        assert_eq!(client.close_reason().map(|(_, words)| words), Some(message.clone()));
        (RejectKind::of(&message), message)
    }

    /// A player who drops out of a P2P match gets back in through the same tunnel every time,
    /// with all of the match.
    #[test]
    fn many_p2p_rejoins_each_catch_up() {
        let host = NetHost::bind("127.0.0.1:0", lobby()).expect("bind host");
        let tunnel = P2pTunnelHost::start(host.local_addr().unwrap(), P2pNetwork::Loopback).expect("p2p host");
        let guest = P2pTunnelGuest::connect(&tunnel.room_code(), P2pNetwork::Loopback, WAIT).expect("p2p guest");
        let addr = guest.local_addr().to_string();
        let mut client = NetClient::connect(&addr, "Remote", None).expect("client over p2p");
        let ServerMsg::Welcome { rejoin_token, .. } =
            wait_for(&client, &mut Vec::new(), |m| matches!(m, ServerMsg::Welcome { .. }))
        else {
            unreachable!()
        };
        host.start_match().expect("start");
        let mut tick = 0;
        for round in 0..15 {
            for _ in 0..100 {
                host.seal_and_broadcast_tick(tick, Some(tick));
                tick += 1;
            }
            // Every other time the old line is still up, as after a cut the host has not noticed.
            let old = (round % 2 == 0).then_some(client);
            client = NetClient::connect(&addr, "Remote", Some(rejoin_token.clone())).expect("rejoin over p2p");
            let ServerMsg::RejoinCatchup { history, .. } =
                wait_for(&client, &mut Vec::new(), |m| matches!(m, ServerMsg::RejoinCatchup { .. }))
            else {
                unreachable!()
            };
            assert!(history.iter().map(|bundle| bundle.tick).eq(0..tick), "round {round}");
            if let Some(old) = old {
                let start = Instant::now();
                while old.is_connected() {
                    assert!(start.elapsed() < WAIT, "the old line is still up");
                    thread::sleep(Duration::from_millis(5));
                }
                assert_eq!(old.close_reason().map(|(kind, _)| kind), Some(RejectKind::Superseded));
            }
            assert!(client.is_connected());
        }
    }

    /// "Connected to the room through the P2P tunnel", and then nothing: every way that could
    /// happen ends in words now.
    #[test]
    fn a_p2p_guest_who_is_not_let_in_hears_why() {
        let host = NetHost::bind("127.0.0.1:0", lobby()).expect("bind host");
        let tunnel = P2pTunnelHost::start(host.local_addr().unwrap(), P2pNetwork::Loopback).expect("p2p host");
        let guest = P2pTunnelGuest::connect(&tunnel.room_code(), P2pNetwork::Loopback, WAIT).expect("p2p guest");
        let addr = guest.local_addr().to_string();
        let join = |token: Option<&str>, build: String| {
            NetClient::connect_as(&addr, "Remote", token.map(str::to_string), build).expect("client over p2p")
        };
        let local = poz2_version::wire_version;

        assert_eq!(refused(&join(Some("stale"), local())).0, RejectKind::BadToken);
        let first = join(None, local());
        let ServerMsg::Welcome { rejoin_token, .. } =
            wait_for(&first, &mut Vec::new(), |m| matches!(m, ServerMsg::Welcome { .. }))
        else {
            unreachable!()
        };
        let second = join(None, local());
        wait_for(&second, &mut Vec::new(), |m| matches!(m, ServerMsg::Welcome { .. }));
        assert_eq!(refused(&join(None, local())).0, RejectKind::Full);
        host.start_match().expect("start");
        assert_eq!(refused(&join(None, local())).0, RejectKind::AlreadyStarted);
        let (kind, words) = refused(&join(Some(&rejoin_token), "0.64.0+0ddba11".into()));
        assert_eq!(kind, RejectKind::VersionMismatch, "{words}");

        // The lobby is gone, the tunnel is not.
        drop(host);
        let start = Instant::now();
        while first.is_connected() || second.is_connected() {
            assert!(start.elapsed() < WAIT, "the guests never noticed");
            thread::sleep(Duration::from_millis(5));
        }
        let (kind, words) = refused(&join(None, local()));
        assert_eq!((kind, words.as_str()), (RejectKind::Closed, ROOM_GONE));
    }

    /// The host's machine is gone; the local port still takes connections.
    #[test]
    fn a_p2p_guest_hears_that_the_host_is_gone() {
        let host = NetHost::bind("127.0.0.1:0", lobby()).expect("bind host");
        let tunnel = P2pTunnelHost::start(host.local_addr().unwrap(), P2pNetwork::Loopback).expect("p2p host");
        let guest = P2pTunnelGuest::connect(&tunnel.room_code(), P2pNetwork::Loopback, Duration::from_secs(2))
            .expect("p2p guest");
        drop(tunnel);
        drop(host);
        let start = Instant::now();
        while guest.is_connected() {
            assert!(start.elapsed() < WAIT, "the tunnel never noticed");
            thread::sleep(Duration::from_millis(5));
        }
        let client = NetClient::connect(&guest.local_addr().to_string(), "Remote", None).expect("local port");
        let (kind, words) = refused(&client);
        assert_eq!((kind, words.as_str()), (RejectKind::Unreachable, HOST_GONE));
    }

    /// BUG-440, by hand (`cargo test -p poz2-net --features p2p -- --ignored internet`): the
    /// real thing, through n0's public relays and address lookup. Needs internet access.
    #[test]
    #[ignore = "needs internet access to the public iroh relays"]
    fn m78_p2p_internet_relay_smoke() {
        let host = NetHost::bind("127.0.0.1:0", lobby()).expect("bind host");
        let tunnel = P2pTunnelHost::start(host.local_addr().unwrap(), P2pNetwork::Internet).expect("p2p host");
        assert!(tunnel.has_relay(), "the host reached a public relay");
        let code = tunnel.room_code();
        let guest = P2pTunnelGuest::connect(&code, P2pNetwork::Internet, P2P_CONNECT_TIMEOUT).expect("p2p guest");
        let client = NetClient::connect(&guest.local_addr().to_string(), "Remote", None).expect("client");
        let mut buf = Vec::new();
        wait_for(&client, &mut buf, |m| matches!(m, ServerMsg::Welcome { .. }));
    }

    /// BUG-440: a stale or mistyped code fails with a readable error instead of hanging.
    #[test]
    fn m78_p2p_bad_or_dead_room_code_fails_cleanly() {
        let err = P2pTunnelGuest::connect("POZ2-NOTACODE", P2pNetwork::Loopback, Duration::from_secs(1))
            .err()
            .expect("garbage code");
        assert!(format!("{err:#}").contains("room code"), "{err:#}");

        // A well-formed code for a host that has gone away.
        let code = {
            let host = NetHost::bind("127.0.0.1:0", lobby()).unwrap();
            let tunnel = P2pTunnelHost::start(host.local_addr().unwrap(), P2pNetwork::Loopback).unwrap();
            tunnel.room_code()
        };
        let start = Instant::now();
        let result = P2pTunnelGuest::connect(&code, P2pNetwork::Loopback, Duration::from_secs(2));
        assert!(result.is_err(), "a closed room cannot be joined");
        assert!(start.elapsed() < Duration::from_secs(8), "the timeout holds");
    }
}
