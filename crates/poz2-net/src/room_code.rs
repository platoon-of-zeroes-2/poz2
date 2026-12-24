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

/// Printed before every room code.
pub const ROOM_CODE_PREFIX: &str = "POZ2-";

/// Format version byte inside the code.
const ROOM_CODE_VERSION: u8 = 1;

/// At most this many direct addresses are packed (the rest are found by hole punching).
pub const ROOM_CODE_MAX_ADDRS: usize = 6;

/// RFC 4648 base32 alphabet.
const B32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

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
        let trimmed = text.trim();
        let body = trimmed
            .get(..ROOM_CODE_PREFIX.len())
            .filter(|head| head.eq_ignore_ascii_case(ROOM_CODE_PREFIX))
            .map_or(trimmed, |_| &trimmed[ROOM_CODE_PREFIX.len()..]);
        let clean: String = body
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .collect();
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
    fn m78_base32_matches_rfc4648_vectors() {
        assert_eq!(base32_encode(b"f"), "MY");
        assert_eq!(base32_encode(b"fo"), "MZXQ");
        assert_eq!(base32_encode(b"foobar"), "MZXW6YTBOI");
        assert_eq!(base32_decode("mzxw6ytboi").unwrap(), b"foobar");
    }
}
