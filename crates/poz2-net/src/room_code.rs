//! Milestone 78 (BUG-440): the P2P **room code** a host shares and a guest pastes.
//!
//! A room code is everything a guest needs to dial the host's `iroh` endpoint with no port
//! forwarding and no central server: the endpoint's public key, its home relay (the public
//! fallback when hole punching fails) and the UDP addresses it saw for itself. It is packed
//! into a small binary record and written as `POZ2-` plus unpadded RFC 4648 base32, so it is
//! case-insensitive and survives chat programs, line wraps and hand typing (spaces, dashes
//! and line breaks after the prefix are ignored).
//!
//! The type is plain data and builds without the `p2p` feature; [`crate::p2p`] turns it into
//! an `iroh` address.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use crate::directory::split_host_port;

/// Printed before every room code.
pub const ROOM_CODE_PREFIX: &str = "POZ2-";

/// Format version byte inside the code.
const ROOM_CODE_VERSION: u8 = 1;

/// At most this many direct addresses are packed (the rest are found by hole punching).
pub const ROOM_CODE_MAX_ADDRS: usize = 6;

/// RFC 4648 base32 alphabet.
const B32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// Printed before the code of a room on a server ([`ServerRoomCode`]). A build from before v0.96.2
/// takes it for a broken [`RoomCode`].
pub const SERVER_ROOM_CODE_PREFIX: &str = "POZ2S-";

/// Format version byte inside a [`ServerRoomCode`].
const SERVER_ROOM_CODE_VERSION: u8 = 1;

/// The longest server address a [`ServerRoomCode`] holds.
const SERVER_ADDR_MAX: usize = 128;

/// A room on a server that its match list does not show ([`crate::SessionLobby::listed`]): where to
/// dial, and which room to ask for there. Written like a [`RoomCode`], after `POZ2S-`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerRoomCode {
    /// The server's session address, `host:port`.
    pub addr: String,
    /// The room's [`crate::SessionLobby::session_id`].
    pub session_id: u64,
}

impl ServerRoomCode {
    /// The code, or why nobody could dial `addr`.
    pub fn encode(&self) -> Result<String, String> {
        check_server_addr(&self.addr)?;
        let mut bytes = vec![SERVER_ROOM_CODE_VERSION, self.addr.len() as u8];
        bytes.extend_from_slice(self.addr.as_bytes());
        bytes.extend_from_slice(&self.session_id.to_be_bytes());
        Ok(format!("{SERVER_ROOM_CODE_PREFIX}{}", base32_encode(&bytes)))
    }

    /// Read a code as [`Self::encode`] writes it; case, whitespace and `-` after the prefix are
    /// ignored.
    pub fn decode(text: &str) -> Result<Self, String> {
        let body = strip_prefix(text, SERVER_ROOM_CODE_PREFIX).ok_or("that is no code of a room on a server")?;
        let bytes = base32_decode(&tidy(body))?;
        let mut cur = Cursor { bytes: &bytes, at: 0 };
        let version = cur.u8()?;
        if version != SERVER_ROOM_CODE_VERSION {
            return Err(format!("this build cannot read room codes of format {version}"));
        }
        let addr_len = usize::from(cur.u8()?);
        let addr = String::from_utf8(cur.take(addr_len)?.to_vec()).map_err(|_| "the server's address is not text")?;
        let session_id = u64::from_be_bytes(cur.take(8)?.try_into().map_err(|_| "short room id")?);
        if cur.at != bytes.len() {
            return Err("room code has trailing data".into());
        }
        check_server_addr(&addr)?;
        Ok(Self { addr, session_id })
    }

    /// The server is the machine that made the code: to anybody else the address means their own.
    pub fn leads_home(&self) -> bool {
        let host = split_host_port(&self.addr, 0).0;
        let this = |ip: IpAddr| ip.is_loopback() || ip.is_unspecified();
        host.parse().map_or(host.eq_ignore_ascii_case("localhost"), this)
    }

    /// Whether `text` says it is such a code, a broken one included.
    pub fn is_meant_by(text: &str) -> bool {
        strip_prefix(text, SERVER_ROOM_CODE_PREFIX).is_some()
    }
}

/// `host:port` with both parts there. Codes come from strangers, so nothing else gets dialed.
fn check_server_addr(addr: &str) -> Result<(), String> {
    let plain = addr.len() <= SERVER_ADDR_MAX && addr.bytes().all(|b| b.is_ascii_graphic());
    let (host, port) = split_host_port(addr, 0);
    (plain && !host.is_empty() && port != 0).then_some(()).ok_or_else(|| "the room code names no server address".into())
}

/// What follows `prefix` in `text`, in either case.
fn strip_prefix<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let text = text.trim();
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then(|| &text[prefix.len()..])
}

/// The characters of a code without what chat programs and people put between them.
fn tidy(body: &str) -> String {
    body.chars().filter(|c| !c.is_whitespace() && *c != '-').collect()
}

/// Where a P2P host can be reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomCode {
    /// The host endpoint's Ed25519 public key (its `iroh` endpoint id).
    pub endpoint_id: [u8; 32],
    /// The host's home relay, such as `https://euw1-1.relay.n0.iroh.network./`.
    pub relay_url: Option<String>,
    /// Direct UDP addresses the host saw for itself.
    pub addrs: Vec<SocketAddr>,
}

impl RoomCode {
    /// `POZ2-` plus base32 of the packed record.
    pub fn encode(&self) -> String {
        let mut bytes = vec![ROOM_CODE_VERSION];
        bytes.extend_from_slice(&self.endpoint_id);
        let relay = self.relay_url.as_deref().unwrap_or("").as_bytes();
        let relay = &relay[..relay.len().min(255)];
        bytes.push(relay.len() as u8);
        bytes.extend_from_slice(relay);
        let addrs: Vec<&SocketAddr> = self.addrs.iter().take(ROOM_CODE_MAX_ADDRS).collect();
        bytes.push(addrs.len() as u8);
        for addr in addrs {
            match addr.ip() {
                IpAddr::V4(ip) => {
                    bytes.push(4);
                    bytes.extend_from_slice(&ip.octets());
                }
                IpAddr::V6(ip) => {
                    bytes.push(6);
                    bytes.extend_from_slice(&ip.octets());
                }
            }
            bytes.extend_from_slice(&addr.port().to_be_bytes());
        }
        format!("{ROOM_CODE_PREFIX}{}", base32_encode(&bytes))
    }

    /// Read a code as [`Self::encode`] writes it. Case, whitespace and `-` separators after
    /// the prefix are ignored, and the `POZ2-` prefix itself is optional.
    pub fn decode(text: &str) -> Result<Self, String> {
        let clean = tidy(strip_prefix(text, ROOM_CODE_PREFIX).unwrap_or(text.trim()));
        if clean.is_empty() {
            return Err("the room code is empty".into());
        }
        let bytes = base32_decode(&clean)?;
        let mut cur = Cursor { bytes: &bytes, at: 0 };
        let version = cur.u8()?;
        if version != ROOM_CODE_VERSION {
            return Err(format!(
                "room code format {version} is not supported by this build (expects {ROOM_CODE_VERSION})"
            ));
        }
        let endpoint_id: [u8; 32] = cur.take(32)?.try_into().map_err(|_| "short endpoint id")?;
        let relay_len = usize::from(cur.u8()?);
        let relay = cur.take(relay_len)?;
        let relay_url = if relay.is_empty() {
            None
        } else {
            Some(String::from_utf8(relay.to_vec()).map_err(|_| "relay address is not text")?)
        };
        let count = usize::from(cur.u8()?);
        if count > ROOM_CODE_MAX_ADDRS {
            return Err("room code lists too many addresses".into());
        }
        let mut addrs = Vec::with_capacity(count);
        for _ in 0..count {
            let ip = match cur.u8()? {
                4 => {
                    let o: [u8; 4] = cur.take(4)?.try_into().map_err(|_| "short address")?;
                    IpAddr::V4(Ipv4Addr::from(o))
                }
                6 => {
                    let o: [u8; 16] = cur.take(16)?.try_into().map_err(|_| "short address")?;
                    IpAddr::V6(Ipv6Addr::from(o))
                }
                other => return Err(format!("unknown address family {other}")),
            };
            let port = u16::from_be_bytes(cur.take(2)?.try_into().map_err(|_| "short port")?);
            addrs.push(SocketAddr::new(ip, port));
        }
        if cur.at != bytes.len() {
            return Err("room code has trailing data".into());
        }
        Ok(Self {
            endpoint_id,
            relay_url,
            addrs,
        })
    }

    /// Whether `text` reads as a room code (and not, say, a `host:port` address).
    pub fn looks_like_code(text: &str) -> bool {
        let t = text.trim();
        t.get(..ROOM_CODE_PREFIX.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(ROOM_CODE_PREFIX))
            && Self::decode(t).is_ok()
    }

    /// Short form for status lines: the first eight base32 characters of the key.
    pub fn short_id(&self) -> String {
        base32_encode(&self.endpoint_id).chars().take(8).collect()
    }
}

struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.at.checked_add(n).ok_or("room code overflow")?;
        let out = self
            .bytes
            .get(self.at..end)
            .ok_or_else(|| "the room code is cut short (copy all of it)".to_string())?;
        self.at = end;
        Ok(out)
    }
}

/// Unpadded RFC 4648 base32.
pub fn base32_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(5) * 8);
    let mut buffer: u32 = 0;
    let mut bits = 0u32;
    for &b in bytes {
        buffer = (buffer << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(B32[((buffer >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(B32[((buffer << (5 - bits)) & 31) as usize] as char);
    }
    out
}

/// Inverse of [`base32_encode`], case-insensitive.
pub fn base32_decode(text: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(text.len() * 5 / 8);
    let mut buffer: u32 = 0;
    let mut bits = 0u32;
    for c in text.bytes() {
        let v = match c.to_ascii_uppercase() {
            c @ b'A'..=b'Z' => c - b'A',
            c @ b'2'..=b'7' => c - b'2' + 26,
            _ => return Err(format!("'{}' is not a room code character", c as char)),
        };
        buffer = (buffer << 5) | u32::from(v);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> RoomCode {
        RoomCode {
            endpoint_id: std::array::from_fn(|i| (i as u8).wrapping_mul(37) ^ 0x5A),
            relay_url: Some("https://relay.example.invalid./".into()),
            addrs: vec![
                "10.1.2.3:51820".parse().unwrap(),
                "[2001:db8::7]:40000".parse().unwrap(),
            ],
        }
    }

    #[test]
    fn m78_room_code_round_trips() {
        let code = sample();
        let text = code.encode();
        assert!(text.starts_with(ROOM_CODE_PREFIX));
        assert!(text[ROOM_CODE_PREFIX.len()..].bytes().all(|b| B32.contains(&b)), "{text}");
        assert_eq!(RoomCode::decode(&text).unwrap(), code);
        assert!(RoomCode::looks_like_code(&text));
    }

    #[test]
    fn m78_room_code_survives_case_spaces_and_line_breaks() {
        let code = sample();
        let text = code.encode();
        let body = &text[ROOM_CODE_PREFIX.len()..];
        let mangled = format!(
            "  poz2-{}\n{} - {}  ",
            body[..20].to_lowercase(),
            &body[20..40],
            &body[40..]
        );
        assert_eq!(RoomCode::decode(&mangled).unwrap(), code);
        // The prefix is optional.
        assert_eq!(RoomCode::decode(body).unwrap(), code);
    }

    #[test]
    fn m78_room_code_rejects_garbage_and_truncation() {
        let text = sample().encode();
        assert!(RoomCode::decode("").is_err());
        assert!(RoomCode::decode("POZ2-").is_err());
        assert!(RoomCode::decode("POZ2-!!!!").is_err());
        assert!(RoomCode::decode(&text[..text.len() - 6]).is_err(), "a cut-short code fails cleanly");
        assert!(!RoomCode::looks_like_code("127.0.0.1:17777"));
        assert!(!RoomCode::looks_like_code("game.example.invalid:7777"));
    }

    #[test]
    fn m78_room_code_without_relay_or_addrs() {
        let code = RoomCode {
            endpoint_id: [7; 32],
            relay_url: None,
            addrs: Vec::new(),
        };
        assert_eq!(RoomCode::decode(&code.encode()).unwrap(), code);
        assert_eq!(code.short_id().len(), 8);
    }

    #[test]
    fn a_room_on_a_server_has_a_code_of_its_own_kind() {
        for addr in ["198.51.100.7:7477", "game.example.invalid:7777", "[2001:db8::7]:7477"] {
            let code = ServerRoomCode { addr: addr.into(), session_id: 0xFEDC_BA98_7654_3210 };
            let text = code.encode().unwrap();
            assert!(text.starts_with(SERVER_ROOM_CODE_PREFIX), "{text}");
            assert_eq!(ServerRoomCode::decode(&text).unwrap(), code);
            let typed = format!(" {}\n-{} ", text[..15].to_lowercase(), &text[15..]);
            assert_eq!(ServerRoomCode::decode(&typed).unwrap(), code, "however it was pasted");
            for cut in 0..text.len() {
                assert!(ServerRoomCode::decode(&text[..cut]).is_err(), "cut at {cut}");
            }
            // An older build says that the ticket is broken instead of dialing something else.
            assert!(RoomCode::decode(&text).is_err() && !RoomCode::looks_like_code(&text));
        }
        assert!(ServerRoomCode::decode(&sample().encode()).is_err());
        let home = |addr: &str| ServerRoomCode { addr: addr.into(), session_id: 1 }.leads_home();
        assert!(["127.0.0.1:7477", "0.0.0.0:7777", "[::1]:7477", "LocalHost:7477"].into_iter().all(home));
        assert!(!["198.51.100.7:7477", "game.example.invalid:7777"].into_iter().any(home));
        let endless = "h".repeat(SERVER_ADDR_MAX);
        for bad in ["", ":7477", "somewhere", "host:0", "ho st:7477", "h\u{e4}:7477", &format!("{endless}:7477")] {
            let code = ServerRoomCode { addr: bad.into(), session_id: 1 };
            assert!(code.encode().is_err(), "{bad:?}");
            // Nor does a guest dial it when somebody makes such a code by hand.
            let mut bytes = vec![SERVER_ROOM_CODE_VERSION, bad.len() as u8];
            bytes.extend_from_slice(bad.as_bytes());
            bytes.extend_from_slice(&[0; 8]);
            let made = format!("{SERVER_ROOM_CODE_PREFIX}{}", base32_encode(&bytes));
            assert!(ServerRoomCode::decode(&made).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn m78_base32_matches_rfc4648_vectors() {
        assert_eq!(base32_encode(b"f"), "MY");
        assert_eq!(base32_encode(b"fo"), "MZXQ");
        assert_eq!(base32_encode(b"foobar"), "MZXW6YTBOI");
        assert_eq!(base32_decode("mzxw6ytboi").unwrap(), b"foobar");
    }
}
