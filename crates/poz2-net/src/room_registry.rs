//! Short room codes: six characters to read out instead of a whole `POZ2-...` ticket.
//!
//! A P2P host registers the ticket of its room ([`crate::RoomCode`]) with a matchmaker and gets
//! a code back ([`crate::DirectoryMsg::RegisterRoomCode`]); a guest has it looked up
//! ([`crate::DirectoryMsg::ResolveRoomCode`]) and dials the ticket as if it had been pasted. The
//! matchmaker carries none of the game. A code lives as long as the connection that registered
//! it, and [`ROOM_CODE_TTL`] at most.
//!
//! The same works for a room on a server that its match list does not show: its ticket is a
//! [`ServerRoomCode`] (`POZ2S-...`), and the guest dials that server.
//!
//! [`RoomCodeLease`] is the host's side of that, [`resolve_room_code`] the guest's.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::anyhow;

use crate::automatch::{PARTY_CODE_CHARS, normalize_party_code};
use crate::directory::DirectoryMsg;
use crate::matchmaker::DirectoryClient;
use crate::room_code::{ROOM_CODE_PREFIX, RoomCode, ServerRoomCode};

/// Characters of a short room code: [`crate::PARTY_CODE_LEN`], from the same letters and digits
/// (no `0`, `O`, `1`, `I` or `L`).
pub const SHORT_ROOM_CODE_LEN: usize = crate::automatch::PARTY_CODE_LEN;

/// How long a code is good for. The host renews it by registering its ticket again.
pub const ROOM_CODE_TTL: Duration = Duration::from_secs(2 * 60 * 60);

/// The longest ticket a matchmaker takes. The longest one a build makes is under 700.
pub const MAX_ROOM_TICKET_CHARS: usize = 1024;

/// Most codes at once.
const MAX_ROOMS: usize = 4096;
/// Registrations and look-ups one connection may make in [`WINDOW_MS`].
const MAX_ASKS: u32 = 30;
const WINDOW_MS: u64 = 60_000;

/// What somebody typed or pasted to join a room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoomCodeInput {
    /// A whole ticket, tidied up: dial it. Either a [`RoomCode`] or a [`ServerRoomCode`].
    Ticket(String),
    /// A short code, normalized: have it looked up first.
    Short(String),
}

impl RoomCodeInput {
    /// Read `text` as a short code (`k7m-2qx`) or a ticket (`POZ2-...`); case, spaces and dashes
    /// do not matter. The error is for the player to read.
    pub fn parse(text: &str) -> Result<Self, String> {
        if let Some(code) = normalize_party_code(text) {
            return Ok(Self::Short(code));
        }
        let text = text.trim();
        let is_ticket = text.get(..ROOM_CODE_PREFIX.len()).is_some_and(|head| head.eq_ignore_ascii_case(ROOM_CODE_PREFIX));
        match tidy_ticket(text) {
            Ok(ticket) => Ok(Self::Ticket(ticket)),
            Err(why) if is_ticket || ServerRoomCode::is_meant_by(text) || text.is_empty() => Err(why),
            Err(_) => Err(format!(
                "that is no room code: it has {SHORT_ROOM_CODE_LEN} letters and digits, or starts with {ROOM_CODE_PREFIX}"
            )),
        }
    }
}

/// `text` as its ticket is written, of whichever kind, or what is wrong with it.
fn tidy_ticket(text: &str) -> Result<String, String> {
    if ServerRoomCode::is_meant_by(text) {
        return ServerRoomCode::decode(text)?.encode();
    }
    Ok(RoomCode::decode(text)?.encode())
}

#[derive(Debug)]
struct Room {
    conn: u64,
    ticket: String,
    until_ms: u64,
}

/// The matchmaker's table of codes: one per connection.
#[derive(Debug)]
pub(crate) struct RoomRegistry {
    rooms: BTreeMap<String, Room>,
    /// Per connection: when its window began, and what it asked for since.
    asks: BTreeMap<u64, (u64, u32)>,
    rng: u64,
}

impl RoomRegistry {
    /// `seed` has to be a secret: who knows it knows the codes.
    pub(crate) fn new(seed: u64) -> Self {
        Self { rooms: BTreeMap::new(), asks: BTreeMap::new(), rng: seed }
    }

    /// Guessing codes is what this is against.
    fn allow(&mut self, conn: u64, now_ms: u64) -> Result<(), String> {
        let (since, asked) = self.asks.entry(conn).or_insert((now_ms, 0));
        if now_ms.saturating_sub(*since) >= WINDOW_MS {
            (*since, *asked) = (now_ms, 0);
        }
        if *asked >= MAX_ASKS {
            return Err("too many room codes asked for; try again in a minute".into());
        }
        *asked += 1;
        Ok(())
    }

    /// The code for the room `ticket` leads to, good until `conn` closes. The same ticket keeps
    /// its code and gets a new term; another one replaces it.
    pub(crate) fn register(&mut self, conn: u64, ticket: &str, now_ms: u64) -> Result<String, String> {
        self.allow(conn, now_ms)?;
        if ticket.len() > MAX_ROOM_TICKET_CHARS {
            return Err("that room ticket is too long".into());
        }
        let ticket = tidy_ticket(ticket).map_err(|why| format!("bad room ticket: {why}"))?;
        self.expire(now_ms);
        let until_ms = now_ms.saturating_add(ROOM_CODE_TTL.as_millis() as u64);
        if let Some((code, room)) = self.rooms.iter_mut().find(|(_, room)| room.conn == conn && room.ticket == ticket) {
            room.until_ms = until_ms;
            return Ok(code.clone());
        }
        self.rooms.retain(|_, room| room.conn != conn);
        if self.rooms.len() >= MAX_ROOMS {
            return Err("this server has no free room codes; share the long code instead".into());
        }
        let code = loop {
            let code: String = (0..SHORT_ROOM_CODE_LEN)
                .map(|_| {
                    self.rng = self.rng.wrapping_add(0x9E37_79B9_7F4A_7C15);
                    let roll = crate::draft::splitmix64(self.rng);
                    char::from(PARTY_CODE_CHARS[(roll % PARTY_CODE_CHARS.len() as u64) as usize])
                })
                .collect();
            if !self.rooms.contains_key(&code) {
                break code;
            }
        };
        self.rooms.insert(code.clone(), Room { conn, ticket, until_ms });
        Ok(code)
    }

    /// `(the code as registered, its ticket)`. A code nobody has, or could have, has none.
    pub(crate) fn resolve(&mut self, conn: u64, text: &str, now_ms: u64) -> Result<(String, Option<String>), String> {
        self.allow(conn, now_ms)?;
        let Some(code) = normalize_party_code(text) else {
            // Sent back so that the client can tell its answers apart, but not at any length.
            let shown = text.trim().chars().filter(char::is_ascii_graphic).take(16).collect::<String>();
            return Ok((shown.to_ascii_uppercase(), None));
        };
        let ticket = self.rooms.get(&code).filter(|room| now_ms < room.until_ms).map(|room| room.ticket.clone());
        Ok((code, ticket))
    }

    /// Forget codes whose time is up.
    pub(crate) fn expire(&mut self, now_ms: u64) {
        self.rooms.retain(|_, room| now_ms < room.until_ms);
    }

    /// `conn` is gone, and its room with it.
    pub(crate) fn forget(&mut self, conn: u64) {
        self.rooms.retain(|_, room| room.conn != conn);
        self.asks.remove(&conn);
    }
}

// ---------------------------------------------------------------------------------------
// Client side
// ---------------------------------------------------------------------------------------

/// How often a lease shows the matchmaker (and every router between) that it is still there.
const KEEP_ALIVE: Duration = Duration::from_secs(30);

struct LeaseState {
    code: String,
    renewed: Instant,
    pinged: Instant,
}

/// A host's short code. Keep it for as long as the room is open, and call [`Self::poll`] now
/// and then; dropping it takes the code back.
#[must_use]
pub struct RoomCodeLease {
    client: DirectoryClient,
    ticket: String,
    state: Mutex<LeaseState>,
}

impl RoomCodeLease {
    /// Register `ticket` (a P2P host's `room_code()`, or a [`ServerRoomCode`]) with the matchmaker
    /// at `addr`. Blocks for up to twice `timeout`, so not on the frame loop.
    pub fn open(addr: &str, ticket: &str, timeout: Duration) -> anyhow::Result<Self> {
        let client = DirectoryClient::connect(addr, timeout)?;
        client.send(DirectoryMsg::RegisterRoomCode { ticket: ticket.to_string() })?;
        let answer = client.wait_for(timeout, &mut Vec::new(), |m| {
            matches!(m, DirectoryMsg::RoomCodeRegistered { .. } | DirectoryMsg::Error { .. })
        });
        match answer {
            Some(DirectoryMsg::RoomCodeRegistered { code }) => {
                let now = Instant::now();
                let state = Mutex::new(LeaseState { code, renewed: now, pinged: now });
                Ok(Self { client, ticket: ticket.to_string(), state })
            }
            Some(DirectoryMsg::Error { message }) => Err(anyhow!(message)),
            _ => Err(anyhow!("{addr} gave no room code (it may run an older POZ2 build)")),
        }
    }

    /// Keep the code alive, and return it; `None` once the matchmaker is gone and the code with
    /// it (open a new lease then). Never blocks for long.
    pub fn poll(&self) -> Option<String> {
        let mut state = self.state.lock().unwrap_or_else(|err| err.into_inner());
        for msg in self.client.poll() {
            if let DirectoryMsg::RoomCodeRegistered { code } = msg {
                state.code = code;
            }
        }
        if state.renewed.elapsed() >= ROOM_CODE_TTL / 4 {
            state.renewed = Instant::now();
            let _ = self.client.send(DirectoryMsg::RegisterRoomCode { ticket: self.ticket.clone() });
        } else if state.pinged.elapsed() >= KEEP_ALIVE {
            state.pinged = Instant::now();
            let _ = self.client.send(DirectoryMsg::Ping { seq: 0 });
        }
        self.client.is_connected().then(|| state.code.clone())
    }
}

/// The ticket behind whatever a player typed: a ticket is returned as it is, without asking
/// anybody; a short code is looked up at the matchmaker `addr`. Blocks for up to twice
/// `timeout`. The error is for the player to read.
pub fn resolve_room_code(addr: &str, text: &str, timeout: Duration) -> anyhow::Result<String> {
    let code = match RoomCodeInput::parse(text).map_err(|why| anyhow!(why))? {
        RoomCodeInput::Ticket(ticket) => return Ok(ticket),
        RoomCodeInput::Short(code) => code,
    };
    let client = DirectoryClient::connect(addr, timeout)?;
    client.send(DirectoryMsg::ResolveRoomCode { code: code.clone() })?;
    let answer = client.wait_for(timeout, &mut Vec::new(), |m| {
        matches!(m, DirectoryMsg::RoomCodeResolved { .. } | DirectoryMsg::Error { .. })
    });
    match answer {
        // The server is not trusted to send something that can be dialed.
        Some(DirectoryMsg::RoomCodeResolved { ticket: Some(ticket), .. }) => match tidy_ticket(&ticket) {
            Ok(_) if ticket.len() <= MAX_ROOM_TICKET_CHARS => Ok(ticket),
            _ => Err(anyhow!("{addr} sent a broken ticket for {code}")),
        },
        Some(DirectoryMsg::RoomCodeResolved { .. }) => {
            Err(anyhow!("no open room has the code {code}; check it with the host, who may have closed the room"))
        }
        Some(DirectoryMsg::Error { message }) => Err(anyhow!(message)),
        _ => Err(anyhow!("{addr} did not look the room code up (it may run an older POZ2 build)")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ticket(n: u8) -> String {
        RoomCode { endpoint_id: [n; 32], relay_url: None, addrs: Vec::new() }.encode()
    }

    #[test]
    fn a_code_leads_to_its_ticket_until_its_connection_or_its_time_is_over() {
        let mut book = RoomRegistry::new(7);
        let code = book.register(1, &ticket(1), 0).unwrap();
        assert_eq!(code.len(), 6);
        assert!(code.bytes().all(|b| b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ".contains(&b)), "{code}");
        let typed = format!(" {}-{} ", code[..3].to_lowercase(), &code[3..]);
        assert_eq!(book.resolve(2, &typed, 1), Ok((code.clone(), Some(ticket(1)))));

        assert_eq!(book.register(1, &ticket(1), 10).unwrap(), code, "the same room keeps its code");
        let moved = book.register(1, &ticket(2), 20).unwrap();
        assert_ne!(moved, code);
        assert_eq!(book.resolve(2, &code, 21).unwrap().1, None, "one code per connection");
        assert_eq!(book.resolve(2, &moved, 21).unwrap().1, Some(ticket(2)));

        let ttl = ROOM_CODE_TTL.as_millis() as u64;
        assert_eq!(book.resolve(3, &moved, 20 + ttl).unwrap().1, None, "expired");
        let again = book.register(1, &ticket(2), 30 + ttl).unwrap();
        book.forget(1);
        assert_eq!(book.resolve(3, &again, 31 + ttl).unwrap().1, None, "the host is gone");
        assert!(book.rooms.is_empty() && !book.asks.contains_key(&1));
    }

    #[test]
    fn broken_and_oversized_tickets_get_no_code() {
        let mut book = RoomRegistry::new(7);
        for bad in ["", "POZ2-", "POZ2-NOTATICKET", "K7M2QX", &ticket(1)[..40]] {
            assert!(book.register(1, bad, 0).unwrap_err().contains("bad room ticket"), "{bad}");
        }
        let long = format!("{}{}", ticket(1), "-".repeat(MAX_ROOM_TICKET_CHARS));
        assert!(book.register(1, &long, 0).unwrap_err().contains("too long"));
        assert!(book.rooms.is_empty());
        let most = RoomCode {
            endpoint_id: [255; 32],
            relay_url: Some("r".repeat(255)),
            addrs: (0..6).map(|n| format!("[2001:db8::{n}]:65535").parse().unwrap()).collect(),
        };
        assert!(book.register(1, &most.encode(), 0).is_ok(), "the longest real one fits");
    }

    #[test]
    fn a_room_on_a_server_gets_a_code_too() {
        let code = ServerRoomCode { addr: "game.example.invalid:7477".into(), session_id: 42 };
        let long = code.encode().unwrap();
        let mut book = RoomRegistry::new(7);
        let short = book.register(1, &long, 0).unwrap();
        assert_eq!(book.resolve(2, &short, 1).unwrap().1, Some(long.clone()));
        assert!(book.register(1, &long[..long.len() - 3], 2).unwrap_err().contains("bad room ticket"));

        let typed = format!(" {} ", long.to_lowercase());
        assert_eq!(RoomCodeInput::parse(&typed), Ok(RoomCodeInput::Ticket(long.clone())));
        let cut = RoomCodeInput::parse(&long[..20]).unwrap_err();
        assert!(cut.contains("cut short"), "it says what is wrong with it: {cut}");
    }

    #[test]
    fn a_connection_that_guesses_is_slowed_down_and_the_table_is_bounded() {
        let mut book = RoomRegistry::new(7);
        for _ in 0..MAX_ASKS {
            assert_eq!(book.resolve(1, "AAAAAA", 0).unwrap().1, None);
        }
        assert!(book.resolve(1, "AAAAAA", 0).unwrap_err().contains("too many"));
        assert!(book.register(1, &ticket(1), 0).is_err());
        assert!(book.resolve(2, "AAAAAA", 0).is_ok(), "nobody else is");
        assert!(book.resolve(1, "AAAAAA", WINDOW_MS).is_ok(), "a minute later it may again");

        for conn in 0..MAX_ROOMS as u64 {
            book.register(100 + conn, &ticket(1), WINDOW_MS).unwrap();
        }
        assert!(book.register(9, &ticket(1), WINDOW_MS).unwrap_err().contains("no free room codes"));
    }

    #[test]
    fn a_player_may_type_either_kind_of_code() {
        assert_eq!(RoomCodeInput::parse(" k7m-2qx "), Ok(RoomCodeInput::Short("K7M2QX".into())));
        assert_eq!(RoomCodeInput::parse(&ticket(3).to_lowercase()), Ok(RoomCodeInput::Ticket(ticket(3))));
        assert!(RoomCodeInput::parse("").unwrap_err().contains("empty"));
        assert!(RoomCodeInput::parse(&ticket(3)[..30]).unwrap_err().contains("cut short"));
        assert!(RoomCodeInput::parse("K7M2Q").unwrap_err().contains("no room code"));
        assert!(RoomCodeInput::parse("game.example.invalid:7777").is_err());
    }
}
