//! Device codes: taking a player to another computer without an account anywhere.
//!
//! A player is the secret key in `player_identity.key` ([`PlayerIdentity`]). The old computer puts
//! that key, the display name and some settings into a [`DeviceBundle`], makes up a [`DeviceCode`]
//! (`XXXX-XXXX-XXXX`) and encrypts the bundle under it. The matchmaker keeps the encrypted bundle
//! for [`DEVICE_CODE_TTL`]; the new computer, where the player types the code, fetches and opens
//! it.
//!
//! **The server cannot read what it keeps.** From the code both computers derive a master secret
//! with Argon2id, and from that, under different labels, a *lookup token* and an AES-256-GCM key.
//! Only the token ever goes to the server; neither the code nor the key does. A code has 59 random
//! bits and every guess costs [`KDF_MEMORY_KIB`] of memory, so somebody who keeps the token and the
//! encrypted bundle cannot try them all either. The token is authenticated with the bundle, so a
//! server cannot pass one player's bundle off as another's.
//!
//! The server hands a bundle out once and forgets it at that moment ([`PairingRelay`]), takes one
//! per player at a time, and stops listening to whoever keeps asking for tokens that do not exist.
//! Nothing of this is logged.

use std::collections::BTreeMap;
use std::fmt;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use anyhow::{anyhow, bail};
use poz2_version::release::{hex, sha256};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::automatch::PARTY_CODE_CHARS;
use crate::crowd::Allowance;
use crate::identity::{PlayerIdentity, random_bytes};

/// In [`crate::DirectoryMsg::Features`] of a server that passes device codes on.
pub const DEVICE_PAIRING_FEATURE: &str = "device-pairing.v1";
/// Characters of a device code, without the dashes: letters and digits that cannot be mistaken for
/// each other (no `0`, `O`, `1`, `I` or `L`).
pub const DEVICE_CODE_LEN: usize = 12;
/// How long a code is good for.
pub const DEVICE_CODE_TTL: Duration = Duration::from_secs(5 * 60);
/// The largest [`SealedBundle::sealed_hex`] a server takes, in characters. It fits the largest
/// frame a server reads from a stranger.
pub const MAX_SEALED_BUNDLE_CHARS: usize = 48 * 1024;
/// The largest [`DeviceBundle::settings`], written out. Leave them out when they are longer.
pub const MAX_BUNDLE_SETTINGS_BYTES: usize = 20 * 1024;

/// What one guess at a code costs.
const KDF_MEMORY_KIB: u32 = 64 * 1024;
const KDF_PASSES: u32 = 3;
/// The code is random and used once, so the salt only keeps this use of Argon2 apart from others.
const KDF_SALT: &[u8] = b"poz2-device-code-v1";
const TOKEN_LABEL: &[u8] = b"poz2-device-code-v1 lookup token\0";
const KEY_LABEL: &[u8] = b"poz2-device-code-v1 bundle key\0";
const BUNDLE_LABEL: &[u8] = b"poz2-device-bundle-v1\0";
const NONCE_BYTES: usize = 12;
const BUNDLE_VERSION: u32 = 1;
const MAX_NAME_CHARS: usize = 64;

/// What the player reads on the old computer and types on the new one. It opens the bundle, so it
/// is as secret as the player's key while it lives: never log it. `Debug` does not show it.
#[derive(Clone, PartialEq, Eq)]
pub struct DeviceCode(Zeroizing<String>);

impl fmt::Debug for DeviceCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DeviceCode(..)")
    }
}

impl DeviceCode {
    fn generate() -> anyhow::Result<Self> {
        let mut code = Zeroizing::new(String::with_capacity(DEVICE_CODE_LEN));
        // Bytes past the last whole round of the alphabet would favour its first characters.
        let fair = 256 - 256 % PARTY_CODE_CHARS.len();
        while code.len() < DEVICE_CODE_LEN {
            let roll = Zeroizing::new(random_bytes::<32>()?);
            let fit = roll.iter().map(|byte| usize::from(*byte)).filter(|roll| *roll < fair);
            let left = DEVICE_CODE_LEN - code.len();
            code.extend(fit.take(left).map(|roll| char::from(PARTY_CODE_CHARS[roll % PARTY_CODE_CHARS.len()])));
        }
        Ok(Self(code))
    }

    /// Read what a player typed or pasted: case, spaces and dashes do not matter. `None` when it
    /// cannot be a code.
    pub fn parse(text: &str) -> Option<Self> {
        let kept = text.chars().filter(|c| !c.is_whitespace() && !matches!(c, '-' | '\u{2013}' | '\u{2014}'));
        let code: Zeroizing<String> = Zeroizing::new(kept.map(|c| c.to_ascii_uppercase()).take(DEVICE_CODE_LEN + 1).collect());
        let whole = code.len() == DEVICE_CODE_LEN && code.bytes().all(|b| PARTY_CODE_CHARS.contains(&b));
        whole.then_some(Self(code))
    }

    /// `XXXX-XXXX-XXXX`, for the player to read.
    pub fn shown(&self) -> String {
        let groups: Vec<&str> = (0..DEVICE_CODE_LEN).step_by(4).map(|at| &self.0[at..at + 4]).collect();
        groups.join("-")
    }

    /// Takes a good part of a second and [`KDF_MEMORY_KIB`]: call it off the frame loop.
    pub fn keys(&self) -> anyhow::Result<DeviceCodeKeys> {
        let params = argon2::Params::new(KDF_MEMORY_KIB, KDF_PASSES, 1, Some(32)).map_err(|err| anyhow!("{err}"))?;
        let kdf = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
        let mut master = Zeroizing::new([0u8; 32]);
        kdf.hash_password_into(self.0.as_bytes(), KDF_SALT, &mut *master).map_err(|err| anyhow!("{err}"))?;
        let derive = |label: &[u8]| sha256(&Zeroizing::new([label, &*master].concat()));
        Ok(DeviceCodeKeys { lookup_hex: hex(&derive(TOKEN_LABEL)), key: Zeroizing::new(derive(KEY_LABEL)) })
    }
}

/// What a [`DeviceCode`] stands for: where the bundle is, and what opens it.
pub struct DeviceCodeKeys {
    lookup_hex: String,
    key: Zeroizing<[u8; 32]>,
}

impl fmt::Debug for DeviceCodeKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DeviceCodeKeys(..)")
    }
}

impl DeviceCodeKeys {
    /// The token the server knows the bundle by. It says nothing about the code or the key.
    pub fn lookup_hex(&self) -> &str {
        &self.lookup_hex
    }

    fn cipher(&self) -> Aes256Gcm {
        Aes256Gcm::new(&Key::<Aes256Gcm>::from(*self.key))
    }

    fn bound_to(&self) -> Vec<u8> {
        [BUNDLE_LABEL, self.lookup_hex.as_bytes()].concat()
    }

    /// Open what the server had under [`Self::lookup_hex`]. The error is for the player to read.
    pub fn open(&self, sealed_hex: &str) -> Result<DeviceBundle, String> {
        const DAMAGED: &str = "The server sent something this code does not open. Make a new code and try again.";
        let sealed = bytes_from_hex(sealed_hex).filter(|sealed| sealed.len() > NONCE_BYTES).ok_or(DAMAGED)?;
        let (nonce, text) = sealed.split_at(NONCE_BYTES);
        let nonce = Nonce::try_from(nonce).map_err(|_| DAMAGED)?;
        let payload = Payload { msg: text, aad: &self.bound_to() };
        let plain = Zeroizing::new(self.cipher().decrypt(&nonce, payload).map_err(|_| DAMAGED)?);
        DeviceBundle::read(&plain)
    }
}

/// An encrypted [`DeviceBundle`], ready for the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedBundle {
    pub lookup_hex: String,
    pub sealed_hex: String,
}

/// Everything that makes the new computer the same player.
#[derive(Debug)]
pub struct DeviceBundle {
    pub identity: Arc<PlayerIdentity>,
    /// Empty when the player never chose one.
    pub display_name: String,
    /// Loadouts and whatever else the game wants to take along; `null` for nothing. This module
    /// does not look at it.
    pub settings: serde_json::Value,
}

/// How a bundle is written. The key is the secret one.
#[derive(Serialize, Deserialize)]
struct BundleText {
    v: u32,
    key_hex: Zeroizing<String>,
    #[serde(default)]
    display_name: String,
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    settings: serde_json::Value,
}

impl DeviceBundle {
    /// Make up a code and encrypt the bundle under it. Slow like [`DeviceCode::keys`].
    pub fn seal(&self) -> anyhow::Result<(DeviceCode, SealedBundle)> {
        let code = DeviceCode::generate()?;
        let sealed = self.seal_with(&code.keys()?)?;
        Ok((code, sealed))
    }

    fn seal_with(&self, keys: &DeviceCodeKeys) -> anyhow::Result<SealedBundle> {
        let text = BundleText {
            v: BUNDLE_VERSION,
            key_hex: self.identity.secret_hex(),
            display_name: self.display_name.chars().take(MAX_NAME_CHARS).collect(),
            settings: self.settings.clone(),
        };
        let plain = Zeroizing::new(serde_json::to_vec(&text)?);
        let nonce = random_bytes::<NONCE_BYTES>()?;
        let payload = Payload { msg: &plain, aad: &keys.bound_to() };
        let sealed = keys.cipher().encrypt(&Nonce::from(nonce), payload).map_err(|_| anyhow!("encryption failed"))?;
        let sealed_hex = hex(&nonce) + &hex(&sealed);
        if sealed_hex.len() > MAX_SEALED_BUNDLE_CHARS {
            bail!("the settings are too long to send");
        }
        Ok(SealedBundle { lookup_hex: keys.lookup_hex.clone(), sealed_hex })
    }

    fn read(plain: &[u8]) -> Result<Self, String> {
        #[derive(Deserialize)]
        struct Version {
            v: u32,
        }
        const UNREADABLE: &str = "The code opened, but there was no player key in it.";
        let Version { v } = serde_json::from_slice(plain).map_err(|_| UNREADABLE)?;
        if v != BUNDLE_VERSION {
            return Err("The other computer has a newer version of the game. Update this one first.".into());
        }
        let text: BundleText = serde_json::from_slice(plain).map_err(|_| UNREADABLE)?;
        let identity = PlayerIdentity::from_secret_hex(&text.key_hex).ok_or(UNREADABLE)?;
        let display_name = text.display_name.chars().filter(|c| !c.is_control()).take(MAX_NAME_CHARS).collect();
        Ok(Self { identity: Arc::new(identity), display_name, settings: text.settings })
    }
}

fn bytes_from_hex(text: &str) -> Option<Vec<u8>> {
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    let digit = |b: u8| char::from(b).to_digit(16);
    let bytes = pairs.iter().map(|[high, low]| Some((digit(*high)? << 4 | digit(*low)?) as u8));
    bytes.collect::<Option<Vec<u8>>>().filter(|_| rest.is_empty())
}

/// Why the server did not take or find a bundle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DevicePairingRefusal {
    /// Only a verified player with a name can make a code.
    NotVerified,
    /// No such code: mistyped, used already, or older than [`DEVICE_CODE_TTL`]. The server cannot
    /// tell which.
    NotFound,
    /// Too many codes that do not exist, or too many made.
    TooMany,
    /// It is no encrypted bundle, or too long.
    Malformed,
    /// A reason of a newer server's.
    #[serde(other)]
    Other,
}

impl DevicePairingRefusal {
    /// What to tell the player.
    pub fn text(self) -> &'static str {
        match self {
            Self::NotVerified => "Pick a player name of your own first, then make a code.",
            Self::NotFound => "No such code on this server. It may be mistyped, used already, or more than 5 minutes old.",
            Self::TooMany => "Too many codes tried. Wait ten minutes, then make a new one.",
            Self::Malformed => "The server did not take the code. Update the game and try again.",
            Self::Other => "The server refused. Try again later.",
        }
    }
}

/// Codes that wait at once on one server.
const MAX_WAITING: usize = 1_000;
const WINDOW: Duration = Duration::from_secs(10 * 60);
/// Wrong tokens one address may ask for in a [`WINDOW`], and one connection, which also counts for
/// players whose address does not ([`crate::crowd::counted_address`]).
const WRONG_PER_ADDRESS: u32 = 10;
const WRONG_PER_CONNECTION: u32 = 5;
/// Codes one address may make in a [`WINDOW`].
const MADE_PER_ADDRESS: u32 = 20;
const MADE_PER_CONNECTION: u32 = 10;

struct Waiting {
    /// The account it is of, and the connection to tell once somebody has it.
    owner: String,
    conn: u64,
    sealed_hex: String,
    until_ms: u64,
}

/// How often a connection did something, and since when.
#[derive(Debug, Clone, Copy, Default)]
struct Tries {
    since_ms: u64,
    wrong: u32,
    made: u32,
}

/// The matchmaker's side: encrypted bundles that wait for the other computer. In memory only.
pub(crate) struct PairingRelay {
    waiting: BTreeMap<String, Waiting>,
    tries: BTreeMap<u64, Tries>,
    wrong: Allowance,
    made: Allowance,
}

impl PairingRelay {
    pub(crate) fn new() -> Self {
        Self {
            waiting: BTreeMap::new(),
            tries: BTreeMap::new(),
            wrong: Allowance::new(WRONG_PER_ADDRESS, WINDOW),
            made: Allowance::new(MADE_PER_ADDRESS, WINDOW),
        }
    }

    fn tries_of(&mut self, conn: u64, now_ms: u64) -> &mut Tries {
        let tries = self.tries.entry(conn).or_insert(Tries { since_ms: now_ms, ..Tries::default() });
        if now_ms.saturating_sub(tries.since_ms) >= WINDOW.as_millis() as u64 {
            *tries = Tries { since_ms: now_ms, ..Tries::default() };
        }
        tries
    }

    /// Keep the bundle of `owner`, in place of an earlier one.
    pub(crate) fn offer(
        &mut self,
        (conn, ip): (u64, Option<IpAddr>),
        owner: &str,
        bundle: SealedBundle,
        now_ms: u64,
    ) -> Result<(), DevicePairingRefusal> {
        let SealedBundle { lookup_hex, sealed_hex } = bundle;
        let sealed = sealed_hex.len() <= MAX_SEALED_BUNDLE_CHARS
            && sealed_hex.len() > 2 * NONCE_BYTES
            && sealed_hex.len().is_multiple_of(2)
            && sealed_hex.bytes().all(|b| b.is_ascii_hexdigit());
        if !sealed || !is_token(&lookup_hex) {
            return Err(DevicePairingRefusal::Malformed);
        }
        if self.tries_of(conn, now_ms).made >= MADE_PER_CONNECTION || !self.made.allows(ip, now_ms) {
            return Err(DevicePairingRefusal::TooMany);
        }
        self.expire(now_ms);
        self.waiting.retain(|_, waiting| waiting.owner != owner);
        if self.waiting.len() >= MAX_WAITING || self.waiting.contains_key(&lookup_hex) {
            return Err(DevicePairingRefusal::TooMany);
        }
        self.tries_of(conn, now_ms).made += 1;
        self.made.spend(ip, now_ms);
        let until_ms = now_ms + DEVICE_CODE_TTL.as_millis() as u64;
        self.waiting.insert(lookup_hex, Waiting { owner: owner.to_string(), conn, sealed_hex, until_ms });
        Ok(())
    }

    /// Hand out the bundle under `lookup_hex`, which is gone with that, and say which connection
    /// offered it.
    pub(crate) fn redeem(
        &mut self,
        (conn, ip): (u64, Option<IpAddr>),
        lookup_hex: &str,
        now_ms: u64,
    ) -> Result<(String, u64), DevicePairingRefusal> {
        self.expire(now_ms);
        if self.tries_of(conn, now_ms).wrong >= WRONG_PER_CONNECTION || !self.wrong.allows(ip, now_ms) {
            return Err(DevicePairingRefusal::TooMany);
        }
        if let Some(found) = self.waiting.remove(lookup_hex) {
            return Ok((found.sealed_hex, found.conn));
        }
        self.tries_of(conn, now_ms).wrong += 1;
        self.wrong.spend(ip, now_ms);
        Err(DevicePairingRefusal::NotFound)
    }

    /// `owner` takes their code back.
    pub(crate) fn withdraw(&mut self, owner: &str) {
        self.waiting.retain(|_, waiting| waiting.owner != owner);
    }

    /// Drop what is too old.
    pub(crate) fn expire(&mut self, now_ms: u64) {
        self.waiting.retain(|_, waiting| now_ms < waiting.until_ms);
    }

    /// The connection is closed. Its code stays good: a line that blips should not cost it.
    pub(crate) fn forget(&mut self, conn: u64) {
        self.tries.remove(&conn);
    }
}

fn is_token(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: (u64, Option<IpAddr>) = (1, None);

    fn street(conn: u64) -> (u64, Option<IpAddr>) {
        (conn, Some("203.0.113.9".parse().unwrap()))
    }

    fn bundle() -> DeviceBundle {
        DeviceBundle {
            identity: Arc::new(PlayerIdentity::generate().unwrap()),
            display_name: "Ann".into(),
            settings: serde_json::json!({ "loadouts": ["a", "b"] }),
        }
    }

    fn token(n: u8) -> String {
        hex(&[n; 32])
    }

    fn sealed(n: u8) -> SealedBundle {
        SealedBundle { lookup_hex: token(n), sealed_hex: hex(&[n; 64]) }
    }

    #[test]
    fn a_code_carries_the_whole_player_and_only_the_right_one_opens_it() {
        let ann = bundle();
        let (code, sent) = ann.seal().unwrap();
        // Typed in by hand, in lower case, with the dashes somewhere else.
        let typed = code.shown().to_lowercase().replace('-', " ");
        let keys = DeviceCode::parse(&typed).unwrap().keys().unwrap();
        assert_eq!(keys.lookup_hex(), sent.lookup_hex);
        let back = keys.open(&sent.sealed_hex).unwrap();
        assert_eq!(back.identity.pubkey_hex(), ann.identity.pubkey_hex());
        assert_eq!((back.display_name.as_str(), &back.settings), ("Ann", &ann.settings));

        let wrong = DeviceCode::generate().unwrap().keys().unwrap();
        assert_ne!(wrong.lookup_hex(), sent.lookup_hex);
        assert!(wrong.open(&sent.sealed_hex).is_err());
        // Nor does the right key open what was changed, cut short or kept under another token.
        let mut changed = sent.sealed_hex.clone().into_bytes();
        let last = changed.len() - 1;
        changed[last] = if changed[last] == b'0' { b'1' } else { b'0' };
        for bad in [String::from_utf8(changed).unwrap().as_str(), &sent.sealed_hex[2..], &sent.sealed_hex[..20], "", "zz", "é"] {
            assert!(keys.open(bad).is_err());
        }
        let moved = DeviceCodeKeys { lookup_hex: token(1), key: keys.key.clone() };
        assert!(moved.open(&sent.sealed_hex).is_err());
    }

    /// Everything that leaves the computer, and everything that could end up in a log.
    #[test]
    fn neither_the_key_nor_the_code_can_be_seen_from_outside() {
        let ann = bundle();
        let (code, sent) = ann.seal().unwrap();
        let secret = ann.identity.secret_hex();
        let outside = format!("{sent:?} {code:?} {:?} {ann:?}", code.keys().unwrap()).to_lowercase();
        let in_hex = |text: &str| hex(text.as_bytes());
        for hidden in [secret.to_string(), in_hex(&secret), in_hex("Ann"), code.shown().to_lowercase(), in_hex(&code.0), in_hex("loadouts")] {
            assert!(!outside.contains(&hidden));
        }
        assert!(!outside.contains(&code.0.to_lowercase()) && !outside.contains(&hex(&*code.keys().unwrap().key)));
        // The same bundle under the same code never looks the same twice.
        let keys = code.keys().unwrap();
        assert_ne!(ann.seal_with(&keys).unwrap().sealed_hex, ann.seal_with(&keys).unwrap().sealed_hex);
    }

    #[test]
    fn codes_are_random_and_read_leniently() {
        let code = DeviceCode::generate().unwrap();
        assert_ne!(code, DeviceCode::generate().unwrap());
        let shown = code.shown();
        assert_eq!((shown.len(), shown.matches('-').count()), (14, 2));
        for text in [shown.clone(), shown.to_lowercase(), shown.replace('-', ""), format!("  {} \n", shown.replace('-', " \u{2013} "))] {
            assert_eq!(DeviceCode::parse(&text), Some(code.clone()), "{text}");
        }
        for text in ["", "ABCD-EFGH", "ABCD-EFGH-JKM0", "ABCD-EFGH-JKMNP", "ABCD-EFGH-JKMÉ"] {
            assert_eq!(DeviceCode::parse(text), None, "{text}");
        }
    }

    #[test]
    fn a_bundle_of_a_newer_version_and_one_without_a_key_say_so() {
        let keys = DeviceCode::generate().unwrap().keys().unwrap();
        let open = |plain: &str| {
            let nonce = [7u8; NONCE_BYTES];
            let payload = Payload { msg: plain.as_bytes(), aad: &keys.bound_to() };
            let text = keys.cipher().encrypt(&Nonce::from(nonce), payload).unwrap();
            keys.open(&(hex(&nonce) + &hex(&text))).unwrap_err()
        };
        assert!(open(r#"{"v":2}"#).contains("newer version"));
        assert!(open(r#"{"v":1,"key_hex":"00"}"#).contains("no player key"));
        assert!(open("nonsense").contains("no player key"));
        let huge = DeviceBundle { settings: "x".repeat(MAX_SEALED_BUNDLE_CHARS).into(), ..bundle() };
        assert!(huge.seal_with(&keys).is_err());
        let most = DeviceBundle { settings: "x".repeat(MAX_BUNDLE_SETTINGS_BYTES - 2).into(), ..bundle() };
        assert!(most.seal_with(&keys).is_ok());
    }

    #[test]
    fn a_bundle_is_handed_out_once_and_not_after_five_minutes() {
        let mut relay = PairingRelay::new();
        relay.offer(HOME, "ann", sealed(1), 0).unwrap();
        assert_eq!(relay.redeem((2, None), &token(1), 10), Ok((sealed(1).sealed_hex, 1)));
        assert!(relay.waiting.is_empty(), "nothing of it is left");
        assert_eq!(relay.redeem((2, None), &token(1), 11), Err(DevicePairingRefusal::NotFound));

        let ttl = DEVICE_CODE_TTL.as_millis() as u64;
        relay.offer(HOME, "ann", sealed(2), 100).unwrap();
        relay.expire(100 + ttl - 1);
        assert_eq!(relay.waiting.len(), 1);
        relay.expire(100 + ttl);
        assert!(relay.waiting.is_empty());
        relay.offer(HOME, "ann", sealed(3), 200).unwrap();
        assert_eq!(relay.redeem((3, None), &token(3), 200 + ttl), Err(DevicePairingRefusal::NotFound), "the clock need not tick first");
    }

    #[test]
    fn a_player_has_one_code_at_a_time_and_can_take_it_back() {
        let mut relay = PairingRelay::new();
        relay.offer(HOME, "ann", sealed(1), 0).unwrap();
        relay.offer((5, None), "bob", sealed(2), 0).unwrap();
        relay.offer(HOME, "ann", sealed(3), 1).unwrap();
        assert_eq!(relay.redeem((2, None), &token(1), 2), Err(DevicePairingRefusal::NotFound));
        assert!(relay.offer((6, None), "eve", sealed(2), 2).is_err(), "nobody replaces the bundle of somebody else");
        relay.withdraw("ann");
        assert_eq!(relay.redeem((2, None), &token(3), 3), Err(DevicePairingRefusal::NotFound));
        assert!(relay.redeem((2, None), &token(2), 3).is_ok());
    }

    #[test]
    fn whoever_guesses_is_shut_out_for_a_while() {
        let mut relay = PairingRelay::new();
        relay.offer(HOME, "ann", sealed(1), 0).unwrap();
        for _ in 0..WRONG_PER_CONNECTION {
            assert_eq!(relay.redeem((2, None), &token(9), 0), Err(DevicePairingRefusal::NotFound));
        }
        assert_eq!(relay.redeem((2, None), &token(1), 0), Err(DevicePairingRefusal::TooMany), "not even the right one");
        // A new connection does not help somebody whose address counts.
        for n in 0..WRONG_PER_ADDRESS {
            assert_eq!(relay.redeem(street(10 + u64::from(n)), &token(9), 0), Err(DevicePairingRefusal::NotFound));
        }
        assert_eq!(relay.redeem(street(50), &token(1), 0), Err(DevicePairingRefusal::TooMany));
        // Everybody else gets through, and after a while so do they.
        assert!(relay.redeem((3, None), &token(1), 0).is_ok());
        let later = WINDOW.as_millis() as u64;
        relay.offer((8, None), "ann", sealed(1), later).unwrap();
        assert!(relay.redeem(street(50), &token(1), later).is_ok());
    }

    #[test]
    fn what_is_no_bundle_is_not_kept_and_nobody_fills_the_server() {
        let mut relay = PairingRelay::new();
        let long = SealedBundle { sealed_hex: "0".repeat(MAX_SEALED_BUNDLE_CHARS + 2), ..sealed(1) };
        let odd = SealedBundle { sealed_hex: "0".repeat(101), ..sealed(1) };
        let plain = SealedBundle { sealed_hex: "the secret key itself, as it is!".into(), ..sealed(1) };
        let no_token = SealedBundle { lookup_hex: "ABCD-EFGH-JKMN".into(), ..sealed(1) };
        for bad in [long, odd, plain, no_token] {
            assert_eq!(relay.offer(HOME, "ann", bad, 0), Err(DevicePairingRefusal::Malformed));
        }
        for n in 0..MADE_PER_CONNECTION as u8 {
            relay.offer(HOME, "ann", sealed(n), 0).unwrap();
        }
        assert_eq!(relay.offer(HOME, "ann", sealed(99), 0), Err(DevicePairingRefusal::TooMany));
        for n in 0..MAX_WAITING - 1 {
            let bundle = SealedBundle { lookup_hex: hex(&sha256(&n.to_be_bytes())), ..sealed(1) };
            relay.offer((100 + n as u64, None), &format!("player {n}"), bundle, 0).unwrap();
        }
        assert_eq!(relay.offer((7, None), "late", sealed(200), 0), Err(DevicePairingRefusal::TooMany));
        assert!(relay.offer((7, None), "late", sealed(200), DEVICE_CODE_TTL.as_millis() as u64).is_ok(), "the old ones are gone");
    }
}
