//! One port for every room of a server (#115).
//!
//! A [`GameServer`] of its own listens on a port of its own, so a server with several matches
//! needed a whole range open, and a player behind a firewall that let only the lobby through was
//! matched into a room they could not reach. A [`SessionHub`] listens once and reads the first
//! frame of every connection: its [`NetMsg::Hello`] names the room
//! ([`crate::PeerConfig::room_id`]), which takes the connection from there and never knows the
//! difference.

use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::Context;

use crate::crowd::{Crowd, Place};
use crate::elo::PrivateEloStore;
use crate::protocol::{FIRST_FRAME_TIMEOUT, pump};
use crate::reject;
use crate::server::{Caller, GameServer, Shared, adopt, session_msg};
use crate::session::{SessionConfig, SessionCore};
use crate::session_proto::{NetMsg, SessionPhase};

/// Most connections at once that have yet to say where they want to go.
const MAX_GREETING: usize = 256;
/// And of one address, so that no stranger takes every place by saying nothing. A client says hello
/// at once.
const MAX_GREETING_PER_ADDRESS: usize = 32;

/// The listener many sessions share. Clones are the same hub; dropping the last one closes the
/// port, and the rooms go on with the players they have.
#[derive(Clone)]
pub struct SessionHub {
    port: Arc<Port>,
}

struct Port {
    desk: Arc<Desk>,
    local_addr: SocketAddr,
    accept: Option<JoinHandle<()>>,
}

/// What the accepting and greeting threads know of the hub.
#[derive(Default)]
struct Desk {
    /// By session id, oldest first. A room is gone once its [`GameServer`] is dropped.
    rooms: Mutex<Vec<(u64, Weak<Shared>)>>,
    greeting: AtomicUsize,
    callers: Crowd,
    /// See [`SessionHub::limit_rooms_per_address`].
    rooms_per_address: AtomicUsize,
    stop: AtomicBool,
}

impl SessionHub {
    pub fn bind(addr: &str) -> anyhow::Result<Self> {
        let listener = TcpListener::bind(addr).with_context(|| format!("bind {addr}"))?;
        listener.set_nonblocking(true).context("set listener nonblocking")?;
        let local_addr = listener.local_addr().context("listener address")?;
        let desk = Arc::new(Desk::default());
        let accept_desk = Arc::clone(&desk);
        let accept = thread::Builder::new()
            .name("poz2-hub-accept".to_string())
            .spawn(move || accept_loop(&listener, &accept_desk))
            .context("spawn hub accept thread")?;
        Ok(Self { port: Arc::new(Port { desk, local_addr, accept: Some(accept) }) })
    }

    /// Open a new room on this port.
    pub fn open(&self, cfg: SessionConfig, elo: PrivateEloStore) -> anyhow::Result<GameServer> {
        let server = GameServer::start(cfg, elo, None, self.port.local_addr)?;
        let mut rooms = self.port.desk.lock();
        rooms.retain(|(_, room)| room.upgrade().is_some_and(|room| !room.is_closed()));
        rooms.push((server.session_id(), Arc::downgrade(server.shared())));
        Ok(server)
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.port.local_addr
    }

    /// Let nobody open more than `most` custom rooms that hold only people from their own address
    /// of the internet: with a room for each of their connections, one stranger would have every
    /// room of the server. They may still join others, and come back to their matches. `0`, as at
    /// first, sets no limit. The local network is never counted.
    pub fn limit_rooms_per_address(&self, most: usize) {
        self.port.desk.rooms_per_address.store(most, Ordering::SeqCst);
    }
}

impl Drop for Port {
    fn drop(&mut self) {
        self.desk.stop.store(true, Ordering::SeqCst);
        // The port is free again once this returns.
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
    }
}

impl Desk {
    fn lock(&self) -> MutexGuard<'_, Vec<(u64, Weak<Shared>)>> {
        self.rooms.lock().unwrap_or_else(|err| err.into_inner())
    }

    /// The rooms that are still open, oldest first.
    fn open_rooms(&self) -> Vec<(u64, Arc<Shared>)> {
        let rooms = self.lock();
        let open = rooms.iter().filter_map(|(id, room)| Some((*id, room.upgrade()?)));
        open.filter(|(_, room)| !room.is_closed()).collect()
    }

    /// The room `hello` means. `None` when it is over, or there is none to choose.
    fn room_for(&self, hello: &NetMsg) -> Option<Arc<Shared>> {
        let NetMsg::Hello { name, reconnect_token, spectator, client_version, pubkey_hex, room_id, .. } = hello else {
            return None;
        };
        let mut rooms = self.open_rooms();
        if let Some(wanted) = room_id {
            let wanted = u64::from_str_radix(wanted.trim(), 16).ok()?;
            return rooms.into_iter().find(|(id, _)| *id == wanted).map(|(_, room)| room);
        }
        let mut take = |fits: &dyn Fn(&SessionCore) -> bool| {
            rooms.iter().position(|(_, room)| room.ask(fits)).map(|i| rooms.swap_remove(i).1)
        };
        // Clients from before v0.96.2 cannot name the match they were made for. Its room knows
        // them all the same, by their token or by the seat it keeps for them. One on this build
        // names it, so without a name they do not mean it.
        let names_rooms = poz2_version::builds_match(client_version, &poz2_version::wire_version());
        let token = reconnect_token.is_some();
        if !spectator
            && (token || !names_rooms)
            && let Some(room) = take(&|core| core.holds_seat_for(name, *reconnect_token, pubkey_hex.as_deref()))
        {
            return Some(room);
        }
        // Everybody else typed the server's address: the custom lobby people are in, or the match
        // to watch. A room that cannot take them says why itself. One that is not listed is not
        // told of: whoever is meant to get in has its code.
        let custom = |core: &SessionCore| !core.is_automatch() && core.is_listed();
        let first_choice: &dyn Fn(&SessionCore) -> bool = if *spectator {
            &|core| custom(core) && core.phase() == SessionPhase::InMatch
        } else {
            &|core| custom(core) && core.has_free_seat()
        };
        take(first_choice).or_else(|| take(&custom))
    }

    /// Whether `hello` would open one custom room more for an address that has its share already,
    /// see [`SessionHub::limit_rooms_per_address`].
    fn holds_enough_rooms(&self, from: Option<IpAddr>, room: &Shared, hello: &NetMsg) -> bool {
        let most = self.rooms_per_address.load(Ordering::SeqCst);
        let Some(ip) = from.filter(|_| most > 0) else { return false };
        let NetMsg::Hello { name, reconnect_token, .. } = hello else { return false };
        // Whoever comes back to their match opens nothing.
        let returns = |core: &SessionCore| reconnect_token.is_some() && core.holds_seat_for(name, *reconnect_token, None);
        if !room.is_empty() || room.ask(|core| core.is_automatch() || returns(core)) {
            return false;
        }
        let custom = self.open_rooms().into_iter().filter(|(_, room)| !room.ask(SessionCore::is_automatch));
        custom.filter(|(_, room)| room.is_held_by(ip)).count() >= most
    }

    /// Hear a new connection out and pass it on.
    fn greet(&self, stream: TcpStream, from: IpAddr) {
        let Ok(mut caller) = Caller::new(stream, from) else { return };
        let since = Instant::now();
        while caller.early.is_empty() {
            if self.stop.load(Ordering::SeqCst) {
                return;
            }
            if since.elapsed() >= FIRST_FRAME_TIMEOUT {
                return caller.turn_away(reject::NO_HELLO);
            }
            match pump(&mut caller.reader, &mut caller.dec) {
                Ok(None) | Err(_) => return,
                Ok(Some(frames)) => caller.early = frames,
            }
        }
        match session_msg(&caller.early[0]) {
            Err(why) => caller.turn_away(&why),
            Ok(hello @ NetMsg::Hello { .. }) => match self.room_for(&hello) {
                Some(room) if self.holds_enough_rooms(caller.from, &room, &hello) => {
                    caller.turn_away(reject::TOO_MANY_ROOMS);
                }
                // A room that is full says so itself.
                Some(room) => drop(adopt(&room, caller)),
                None => caller.turn_away(reject::ROOM_GONE),
            },
            Ok(_) => caller.turn_away("send Hello first"),
        }
    }
}

/// Counts one connection being greeted, for as long as it lives.
struct Greeting {
    desk: Arc<Desk>,
    _place: Place,
}

/// Why a connection is not heard out.
#[derive(Debug, PartialEq, Eq)]
enum NoGreeting {
    /// The hub has its hands full.
    Busy,
    /// This address has more than enough of them open.
    TooManyOfThem,
}

impl Greeting {
    fn begin(desk: &Arc<Desk>, ip: IpAddr) -> Result<Self, NoGreeting> {
        let place = desk.callers.enter(ip, MAX_GREETING_PER_ADDRESS).ok_or(NoGreeting::TooManyOfThem)?;
        let before = desk.greeting.fetch_add(1, Ordering::SeqCst);
        let greeting = Self { desk: Arc::clone(desk), _place: place };
        if before < MAX_GREETING { Ok(greeting) } else { Err(NoGreeting::Busy) }
    }
}

impl Drop for Greeting {
    fn drop(&mut self) {
        self.desk.greeting.fetch_sub(1, Ordering::SeqCst);
    }
}

fn accept_loop(listener: &TcpListener, desk: &Arc<Desk>) {
    while !desk.stop.load(Ordering::SeqCst) {
        let Ok((stream, from)) = listener.accept() else {
            thread::sleep(Duration::from_millis(5));
            continue;
        };
        let greeting = match Greeting::begin(desk, from.ip()) {
            Ok(greeting) => greeting,
            Err(NoGreeting::Busy) => {
                if let Ok(caller) = Caller::new(stream, from.ip()) {
                    caller.turn_away(reject::HOST_BUSY);
                }
                continue;
            }
            // Telling them takes a moment that everybody behind them would wait for as well.
            Err(NoGreeting::TooManyOfThem) => continue,
        };
        // Without a thread to spare the connection is dropped, and its count with it.
        let _ = thread::Builder::new().name("poz2-hub-greet".to_string()).spawn(move || greeting.desk.greet(stream, from.ip()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::peer::{GamePeer, PeerConfig, PeerEvent};
    use crate::session_proto::room_id_of;

    /// A stranger with many silent connections used to keep everybody else out of the server.
    #[test]
    fn one_address_cannot_take_every_place_at_the_desk() {
        let desk = Arc::new(Desk::default());
        let stranger: IpAddr = "203.0.113.1".parse().unwrap();
        let mut held: Vec<Greeting> = (0..MAX_GREETING_PER_ADDRESS).map_while(|_| Greeting::begin(&desk, stranger).ok()).collect();
        assert_eq!(held.len(), MAX_GREETING_PER_ADDRESS);
        assert_eq!(Greeting::begin(&desk, stranger).err(), Some(NoGreeting::TooManyOfThem));
        assert_eq!(desk.greeting.load(Ordering::SeqCst), MAX_GREETING_PER_ADDRESS, "a refused one is not counted");
        assert!(Greeting::begin(&desk, "203.0.113.2".parse().unwrap()).is_ok(), "others still get in");
        held.pop();
        assert!(Greeting::begin(&desk, stranger).is_ok(), "one that is through makes room");
    }

    /// A stranger who sat down in every free lobby as soon as it opened had the whole server.
    #[test]
    fn one_address_cannot_hold_every_custom_room() {
        let hub = SessionHub::bind("127.0.0.1:0").unwrap();
        hub.limit_rooms_per_address(2);
        let elo = PrivateEloStore::in_memory;
        let cfg = || SessionConfig { tick_hz: 0, ..SessionConfig::default() };
        let rooms: Vec<GameServer> = (0..5).map(|_| hub.open(cfg(), elo()).unwrap()).collect();
        let door = TcpListener::bind("127.0.0.1:0").unwrap();
        // Somebody who seems to call from `last`, and what became of them.
        let call = |last: u8, room: &GameServer, token: Option<u64>| {
            let cfg = PeerConfig {
                name: "Ann".into(),
                room_id: Some(room_id_of(room.session_id())),
                reconnect_token: token,
                ..PeerConfig::default()
            };
            let mut peer = GamePeer::connect(&door.local_addr().unwrap().to_string(), cfg).unwrap();
            hub.port.desk.greet(door.accept().unwrap().0, IpAddr::from([203, 0, 113, last]));
            let start = Instant::now();
            let refusal = loop {
                let refused = peer.poll().into_iter().find_map(|event| match event {
                    PeerEvent::Disconnected { reason } => Some(reason),
                    _ => None,
                });
                if refused.is_some() || peer.player_id().is_some() {
                    break refused;
                }
                assert!(start.elapsed() < Duration::from_secs(10), "an answer");
                thread::sleep(Duration::from_millis(5));
            };
            (peer, refusal)
        };
        let (_one, welcome) = call(1, &rooms[0], None);
        assert_eq!(welcome, None);
        let (two, welcome) = call(1, &rooms[1], None);
        assert_eq!(welcome, None);
        let (_, refusal) = call(1, &rooms[2], None);
        assert_eq!(refusal.as_deref(), Some(reject::TOO_MANY_ROOMS));
        // The rooms they have are open to their friends, and so is everybody else's.
        assert_eq!(call(1, &rooms[1], None).1, None);
        let (_other, welcome) = call(2, &rooms[2], None);
        assert_eq!(welcome, None);
        let (guest, welcome) = call(1, &rooms[2], None);
        assert_eq!(welcome, None);
        // Whoever is not a stranger may have as many as they like.
        let near = |room: usize| {
            let cfg = PeerConfig { room_id: Some(room_id_of(rooms[room].session_id())), ..PeerConfig::default() };
            GamePeer::connect(&hub.local_addr().to_string(), cfg).unwrap()
        };
        let _near = [near(3), near(4)];
        // A room they left makes way for the next one.
        drop((two, guest));
        let start = Instant::now();
        while rooms[1].lobby().occupied().count() + rooms[2].lobby().occupied().count() > 1 {
            assert!(start.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(call(1, &rooms[1], None).1, None);
    }

    #[test]
    fn the_desk_as_a_whole_has_a_limit_too() {
        let desk = Arc::new(Desk::default());
        let here: IpAddr = "127.0.0.1".parse().unwrap();
        let held: Vec<Greeting> = (0..MAX_GREETING).map_while(|_| Greeting::begin(&desk, here).ok()).collect();
        assert_eq!(held.len(), MAX_GREETING);
        assert_eq!(Greeting::begin(&desk, here).err(), Some(NoGreeting::Busy));
        drop(held);
        assert_eq!(desk.greeting.load(Ordering::SeqCst), 0);
    }
}
