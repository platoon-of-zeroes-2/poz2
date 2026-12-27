//! Who a player is: an Ed25519 key per installation and the server's book of claimed names.
//!
//! A client keeps its secret key in `player_identity.key` ([`PlayerIdentity`]). The matchmaker
//! sends every connection a random challenge; a client that signs it
//! ([`PlayerIdentity::sign_challenge`]) is *verified* and holds its display name: nobody without
//! that key can queue under it any more. A client that does not answer plays on as before,
//! under any name that is not taken.
//!
//! The book is `identities.json` in the server's data folder ([`IdentityStore`]). `poz2-web`
//! writes the same file when somebody links Steam or moves their name to a new key, so the
//! store rereads it whenever it changed on disk, and always before it writes.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, anyhow, bail};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use poz2_version::release::{hex, sha256};
use poz2_version::{DEFAULT_PLAYER_NAME, is_default_player_name};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use crate::ladder::write_atomic_through;

/// The client's secret key file inside its data folder.
pub const IDENTITY_KEY_FILE: &str = "player_identity.key";
/// The server's book of players inside its data folder.
pub const IDENTITIES_FILE: &str = "identities.json";
pub const IDENTITIES_SCHEMA: &str = "poz2.identities.v1";

/// Players the book takes in at most, so that made-up keys cannot fill the disk.
const MAX_IDENTITIES: usize = 200_000;

/// Keeps a signed challenge from being good for anything else the key may ever sign.
const AUTH_DOMAIN: &[u8] = b"poz2-player-auth-v1\0";

/// `N` bytes from the operating system's random source.
fn random_bytes<const N: usize>() -> anyhow::Result<[u8; N]> {
    let mut bytes = [0u8; N];
    getrandom::getrandom(&mut bytes).map_err(|err| anyhow!("no system randomness ({err})"))?;
    Ok(bytes)
}

fn from_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let digits = text.trim().as_bytes();
    if digits.len() != N * 2 {
        return None;
    }
    let mut out = [0u8; N];
    for (byte, pair) in out.iter_mut().zip(digits.as_chunks::<2>().0) {
        let high = char::from(pair[0]).to_digit(16)?;
        let low = char::from(pair[1]).to_digit(16)?;
        *byte = (high << 4 | low) as u8;
    }
    Some(out)
}

/// A fresh challenge for one connection: 32 random bytes in hex.
pub fn new_challenge() -> anyhow::Result<String> {
    Ok(hex(&random_bytes::<32>()?))
}

/// What a client signs. The name is part of it: a proof cannot be reused for another one.
fn auth_message(nonce_hex: &str, display_name: &str) -> Vec<u8> {
    [AUTH_DOMAIN, nonce_hex.as_bytes(), b"\0", display_name.as_bytes()].concat()
}

/// The short public id of a key: the first 8 bytes of its SHA-256, in hex.
pub fn player_id_of(pubkey_hex: &str) -> Option<String> {
    Some(hex(&sha256(&from_hex::<32>(pubkey_hex)?)[..8]))
}

/// A public key the way the book writes it (64 lower-case hex digits), or `None` when it is no
/// Ed25519 key.
pub fn normalize_pubkey(pubkey_hex: &str) -> Option<String> {
    let bytes = from_hex::<32>(pubkey_hex)?;
    VerifyingKey::from_bytes(&bytes).ok()?;
    Some(hex(&bytes))
}

/// Whether `signature_hex` is the signature of `pubkey_hex` under this challenge and name.
pub fn verify_challenge(pubkey_hex: &str, nonce_hex: &str, display_name: &str, signature_hex: &str) -> bool {
    let key = from_hex::<32>(pubkey_hex).and_then(|bytes| VerifyingKey::from_bytes(&bytes).ok());
    let (Some(key), Some(signature)) = (key, from_hex::<64>(signature_hex)) else {
        return false;
    };
    key.verify_strict(&auth_message(nonce_hex, display_name), &Signature::from_bytes(&signature)).is_ok()
}

/// A player's own key. The secret is never printed.
pub struct PlayerIdentity {
    key: SigningKey,
}

impl fmt::Debug for PlayerIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PlayerIdentity({})", self.player_id())
    }
}

impl PlayerIdentity {
    pub fn generate() -> anyhow::Result<Self> {
        let seed = Zeroizing::new(random_bytes::<32>()?);
        Ok(Self { key: SigningKey::from_bytes(&seed) })
    }

    /// The key in `dir`, or a new one saved there. A file that is no key is an error, never
    /// overwritten: it may be the only copy of somebody's name.
    pub fn load_or_create(dir: &Path) -> anyhow::Result<Self> {
        let path = dir.join(IDENTITY_KEY_FILE);
        match Self::load(&path) {
            Ok(Some(identity)) => return Ok(identity),
            Ok(None) => {}
            Err(err) => return Err(err),
        }
        let identity = Self::generate()?;
        if identity.save_new(&path)? {
            return Ok(identity);
        }
        // Another copy of the game was faster.
        Self::load(&path)?.with_context(|| format!("read {}", path.display()))
    }

    /// Read a key file. `None` when there is none.
    pub fn load(path: &Path) -> anyhow::Result<Option<Self>> {
        let text = match fs::read_to_string(path) {
            Ok(text) => Zeroizing::new(text),
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err).with_context(|| format!("read {}", path.display())),
        };
        let Some(mut seed) = from_hex::<32>(&text) else {
            bail!("{} is damaged: it does not hold a player key", path.display());
        };
        let key = SigningKey::from_bytes(&seed);
        seed.zeroize();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let open_to_others = fs::metadata(path).is_ok_and(|meta| meta.permissions().mode() & 0o077 != 0);
            if open_to_others {
                fs::set_permissions(path, fs::Permissions::from_mode(0o600))
                    .with_context(|| format!("make {} private", path.display()))?;
            }
        }
        Ok(Some(Self { key }))
    }

    /// Write the key to `path`, readable by its owner only. `false` when a file is there already.
    fn save_new(&self, path: &Path) -> anyhow::Result<bool> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
        }
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = match options.open(path) {
            Ok(file) => file,
            Err(err) if err.kind() == ErrorKind::AlreadyExists => return Ok(false),
            Err(err) => return Err(err).with_context(|| format!("write {}", path.display())),
        };
        let seed = Zeroizing::new(self.key.to_bytes());
        let text = Zeroizing::new(hex(&*seed) + "\n");
        file.write_all(text.as_bytes()).and_then(|()| file.sync_all()).with_context(|| format!("write {}", path.display()))?;
        Ok(true)
    }

    /// The public key, 64 hex digits.
    pub fn pubkey_hex(&self) -> String {
        hex(&self.key.verifying_key().to_bytes())
    }

    /// [`player_id_of`] this key.
    pub fn player_id(&self) -> String {
        hex(&sha256(&self.key.verifying_key().to_bytes())[..8])
    }

    /// Answer a server's challenge under `display_name`: the signature, 128 hex digits.
    pub fn sign_challenge(&self, nonce_hex: &str, display_name: &str) -> String {
        hex(&self.key.sign(&auth_message(nonce_hex, display_name)).to_bytes())
    }

    /// Prove to the website's `/link` page, at `unix_secs`, that this key is ours: the `sig`
    /// beside `pubkey` and `ts`, 128 hex digits ([`poz2_version::verify_link_proof`]).
    pub fn sign_link_proof(&self, unix_secs: u64) -> String {
        poz2_version::sign_link_proof(&Zeroizing::new(self.key.to_bytes()), unix_secs)
    }
}

/// One player in the book.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct IdentityRecord {
    pub pubkey_hex: String,
    #[serde(default)]
    pub player_id: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub steam_id: Option<String>,
    #[serde(default)]
    pub steam_name: Option<String>,
    #[serde(default)]
    pub coh2_imported_rank: Option<u8>,
    #[serde(default)]
    pub coh2_imported_elo: Option<f64>,
    #[serde(default)]
    pub country_code: Option<String>,
    /// When the Steam account was linked, in seconds since 1970; 0 without one.
    #[serde(default)]
    pub linked_at_epoch_secs: u64,
    /// The key was replaced by a newer one and is good for nothing any more.
    #[serde(default)]
    pub revoked: bool,
    /// Fields written by newer versions or `poz2-web` that this build preserves untouched.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl IdentityRecord {
    pub fn steam_linked(&self) -> bool {
        self.steam_id.is_some()
    }

    /// The player's country, given the one their address is from: what the Steam account says
    /// counts first, and it does not change when they travel.
    pub fn country_or<'a>(&'a self, by_address: &'a str) -> &'a str {
        self.country_code.as_deref().filter(|code| self.steam_linked() && !code.is_empty()).unwrap_or(by_address)
    }

    /// The name this player holds: the display name, else the one from Steam, else `""`. The
    /// game's default name is nobody's, not even in a book from before that was so.
    pub fn claimed_name(&self) -> &str {
        [self.display_name.as_str(), self.steam_name.as_deref().unwrap_or("")]
            .into_iter()
            .map(str::trim)
            .find(|name| !name.is_empty() && !is_default_player_name(name))
            .unwrap_or("")
    }
}

#[derive(Serialize, Deserialize)]
struct IdentityFile {
    #[serde(default)]
    schema: String,
    #[serde(default)]
    players: BTreeMap<String, IdentityRecord>,
    #[serde(flatten)]
    extra: BTreeMap<String, serde_json::Value>,
}

/// Cross-process lockfile (`identities.json.lock`) shared with `poz2-web` so concurrent saves
/// never lose updates. Stale locks older than 30 s are reclaimed automatically.
struct IdentityLock(PathBuf);

impl IdentityLock {
    fn acquire(target: &Path) -> anyhow::Result<Self> {
        if let Some(parent) = target.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
        }
        let lock_path = target.with_extension("json.lock");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            match fs::OpenOptions::new().write(true).create_new(true).open(&lock_path) {
                Ok(mut f) => {
                    let _ = writeln!(f, "{}", std::process::id());
                    return Ok(Self(lock_path));
                }
                Err(err) if err.kind() == ErrorKind::AlreadyExists => {
                    let stale = fs::metadata(&lock_path)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age > std::time::Duration::from_secs(30));
                    if stale {
                        let _ = fs::remove_file(&lock_path);
                        continue;
                    }
                    if std::time::Instant::now() >= deadline {
                        bail!("timed out waiting for {}", lock_path.display());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(15));
                }
                Err(err) => return Err(err).with_context(|| format!("lock {}", lock_path.display())),
            }
        }
    }
}

impl Drop for IdentityLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// What tells one version of the file from the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    modified: Option<SystemTime>,
    len: u64,
    /// The file's own number: a file replaced within one tick of the clock still differs.
    inode: u64,
}

fn stamp(path: &Path) -> anyhow::Result<Option<Stamp>> {
    match fs::metadata(path) {
        Ok(meta) => {
            #[cfg(unix)]
            let inode = std::os::unix::fs::MetadataExt::ino(&meta);
            #[cfg(not(unix))]
            let inode = 0;
            Ok(Some(Stamp { modified: meta.modified().ok(), len: meta.len(), inode }))
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err).with_context(|| format!("read {}", path.display())),
    }
}

/// How names are compared: without case and outer blanks.
fn name_key(name: &str) -> String {
    name.trim().to_lowercase()
}

/// The server's book of verified players, optionally backed by `identities.json`.
#[derive(Debug, Clone, Default)]
pub struct IdentityStore {
    path: Option<PathBuf>,
    players: BTreeMap<String, IdentityRecord>,
    /// Whose name is whose: [`name_key`] to public key.
    names: BTreeMap<String, String>,
    stamp: Option<Stamp>,
}

impl IdentityStore {
    pub fn in_memory() -> Self {
        Self::default()
    }

    /// `<dir>/identities.json` (a missing file is an empty book).
    pub fn load_in(dir: &Path) -> anyhow::Result<Self> {
        Self::load(dir.join(IDENTITIES_FILE))
    }

    pub fn load(path: impl Into<PathBuf>) -> anyhow::Result<Self> {
        let mut store = Self { path: Some(path.into()), ..Self::default() };
        store.refresh()?;
        Ok(store)
    }

    pub fn len(&self) -> usize {
        self.players.len()
    }

    pub fn is_empty(&self) -> bool {
        self.players.is_empty()
    }

    /// Read the file again if it changed on disk; `true` when it did. After an error the book
    /// stays as it was and the next call tries again.
    pub fn refresh(&mut self) -> anyhow::Result<bool> {
        let Some(path) = &self.path else {
            return Ok(false);
        };
        let now = stamp(path)?;
        if now == self.stamp {
            return Ok(false);
        }
        self.players = match now {
            None => BTreeMap::new(),
            Some(_) => {
                let bytes = fs::read(path).with_context(|| format!("read {}", path.display()))?;
                let file: IdentityFile =
                    serde_json::from_slice(&bytes).with_context(|| format!("parse {}", path.display()))?;
                if !file.schema.is_empty() && file.schema != IDENTITIES_SCHEMA {
                    bail!("{} has the schema {}, not {IDENTITIES_SCHEMA}", path.display(), file.schema);
                }
                file.players.into_iter().map(|(key, record)| (key.to_ascii_lowercase(), record)).collect()
            }
        };
        self.stamp = now;
        self.index();
        Ok(true)
    }

    fn index(&mut self) {
        self.names.clear();
        // Should two players hold one name, the one with a Steam account behind it has it.
        for linked in [true, false] {
            for (key, record) in &self.players {
                let name = name_key(record.claimed_name());
                if !record.revoked && record.steam_linked() == linked && !name.is_empty() {
                    self.names.entry(name).or_insert_with(|| key.clone());
                }
            }
        }
    }

    pub fn get(&self, pubkey_hex: &str) -> Option<&IdentityRecord> {
        self.players.get(&pubkey_hex.trim().to_ascii_lowercase())
    }

    /// The verified player who holds `name`.
    pub fn owner_of(&self, name: &str) -> Option<&IdentityRecord> {
        self.players.get(self.names.get(&name_key(name))?)
    }

    /// Whether the holder of `pubkey_hex` (`None`: somebody who proved no key) may play as
    /// `name`. `Err` is what to tell them.
    pub fn check_name(&self, name: &str, pubkey_hex: Option<&str>) -> Result<(), String> {
        let Some(owner) = self.names.get(&name_key(name)) else {
            return Ok(());
        };
        if pubkey_hex.is_some_and(|key| key.trim().eq_ignore_ascii_case(owner)) {
            return Ok(());
        }
        Err(format!(
            "The name \"{}\" is claimed by a verified player. Pick another name, or play from the installation that \
             holds its key.",
            name.trim()
        ))
    }

    /// Give `display_name` to the holder of `pubkey_hex`, who proved the key, and save. The
    /// name they held before is free again. The outer error is trouble with the file, the inner
    /// one what to tell the player.
    pub fn claim(
        &mut self,
        pubkey_hex: &str,
        display_name: &str,
        country_code: Option<&str>,
    ) -> anyhow::Result<Result<IdentityRecord, String>> {
        let _lock = self.path.as_deref().map(IdentityLock::acquire).transpose()?;
        self.refresh()?;
        let Some((key, player_id)) = normalize_pubkey(pubkey_hex).zip(player_id_of(pubkey_hex)) else {
            return Ok(Err("That is not a player key.".into()));
        };
        let old = self.players.get(&key).cloned();
        if old.as_ref().is_some_and(|record| record.revoked) {
            return Ok(Err("This player key was replaced by a newer one. Link Steam again to use this installation.".into()));
        }
        if display_name.trim().is_empty() {
            return Ok(Err("Pick a player name first.".into()));
        }
        if is_default_player_name(display_name) {
            return Ok(Err(format!(
                "\"{DEFAULT_PLAYER_NAME}\" is the name everybody starts with, so nobody can register it. Pick a name of your own."
            )));
        }
        if let Err(why) = self.check_name(display_name, Some(&key)) {
            return Ok(Err(why));
        }
        if old.is_none() && self.players.len() >= MAX_IDENTITIES {
            return Ok(Err("This server cannot register more players.".into()));
        }
        let mut record = old.clone().unwrap_or_default();
        record.pubkey_hex.clone_from(&key);
        record.player_id = player_id;
        record.display_name = display_name.trim().to_string();
        if let Some(country) = country_code {
            record.country_code = Some(record.country_or(country).to_string());
        }
        if old.as_ref() != Some(&record) {
            self.players.insert(key.clone(), record.clone());
            if let Err(err) = self.save() {
                match old {
                    Some(old) => self.players.insert(key, old),
                    None => self.players.remove(&key),
                };
                return Err(err);
            }
            self.index();
        }
        Ok(Ok(record))
    }

    fn save(&mut self) -> anyhow::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let file = IdentityFile {
            schema: IDENTITIES_SCHEMA.into(),
            players: self.players.clone(),
            extra: BTreeMap::new(),
        };
        let tmp = path.with_extension(format!("json.server-{}.tmp", std::process::id()));
        write_atomic_through(path, &tmp, &serde_json::to_vec_pretty(&file)?)?;
        self.stamp = stamp(path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("poz2-identity-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_key_is_made_once_kept_private_and_signs() {
        let dir = temp_dir("key");
        let me = PlayerIdentity::load_or_create(&dir).unwrap();
        let again = PlayerIdentity::load_or_create(&dir).unwrap();
        assert_eq!(me.pubkey_hex(), again.pubkey_hex());
        assert_eq!((me.pubkey_hex().len(), me.player_id().len()), (64, 16));
        assert_eq!(player_id_of(&me.pubkey_hex()), Some(me.player_id()));
        let path = dir.join(IDENTITY_KEY_FILE);
        let secret = fs::read_to_string(&path).unwrap();
        assert!(!format!("{me:?}").contains(secret.trim()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = || fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(), 0o600);
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            PlayerIdentity::load_or_create(&dir).unwrap();
            assert_eq!(mode(), 0o600);
        }

        let nonce = new_challenge().unwrap();
        assert_ne!(nonce, new_challenge().unwrap());
        let signature = again.sign_challenge(&nonce, "Ann");
        assert!(verify_challenge(&me.pubkey_hex(), &nonce, "Ann", &signature));
        assert!(!verify_challenge(&me.pubkey_hex(), &nonce, "Bob", &signature));
        assert!(!verify_challenge(&me.pubkey_hex(), &new_challenge().unwrap(), "Ann", &signature));
        let other = PlayerIdentity::generate().unwrap();
        assert!(!verify_challenge(&other.pubkey_hex(), &nonce, "Ann", &signature));
        for (key, sig) in [("", signature.as_str()), (&"é".repeat(32), &signature), (&me.pubkey_hex(), "00"), (&"00".repeat(32), &"00".repeat(64))] {
            assert!(!verify_challenge(key, &nonce, "Ann", sig));
        }

        fs::write(&path, "oops").unwrap();
        assert!(PlayerIdentity::load_or_create(&dir).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "oops", "a damaged key is not overwritten");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_claimed_name_belongs_to_its_key() {
        let mut book = IdentityStore::in_memory();
        let [ann, eve] = [(); 2].map(|()| PlayerIdentity::generate().unwrap().pubkey_hex());
        assert_eq!(book.check_name("Ann", None), Ok(()));
        let record = book.claim(&ann, " Ann ", Some("DE")).unwrap().unwrap();
        assert_eq!((record.display_name.as_str(), record.country_code.as_deref()), ("Ann", Some("DE")));
        assert!(!record.steam_linked());
        assert!(book.check_name("aNN ", None).unwrap_err().contains("claimed by a verified player"));
        assert!(book.check_name("ann", Some(&eve)).is_err());
        assert_eq!(book.check_name("ann", Some(&ann.to_uppercase())), Ok(()));
        assert!(book.claim(&eve, "ANN", None).unwrap().is_err());
        assert_eq!(book.len(), 1);
        // A new name frees the old one.
        book.claim(&ann, "Anna", None).unwrap().unwrap();
        assert_eq!(book.owner_of("anna").unwrap().country_code.as_deref(), Some("DE"));
        book.claim(&eve, "Ann", None).unwrap().unwrap();
        assert!(book.claim("nonsense", "X", None).unwrap().is_err());
        assert!(book.claim(&eve, "  ", None).unwrap().is_err());
    }

    #[test]
    fn nobody_can_hold_the_default_name() {
        let mut book = IdentityStore::in_memory();
        let [ann, eve] = [(); 2].map(|()| PlayerIdentity::generate().unwrap().pubkey_hex());
        for name in ["Commander", " cOMMANDER ", "COMMANDER"] {
            assert!(book.claim(&ann, name, Some("DE")).unwrap().unwrap_err().contains("Pick a name of your own"), "{name}");
        }
        assert!(book.is_empty());
        assert_eq!(book.check_name("commander", None), Ok(()), "playing under it without a claim stays possible");

        // Registered by an earlier version: it belongs to nobody any more, and its holder goes
        // by the Steam name.
        book.claim(&ann, "Ann", None).unwrap().unwrap();
        let record = book.players.get_mut(&ann).unwrap();
        record.display_name = "Commander".into();
        book.index();
        assert!(book.owner_of("Commander").is_none() && book.get(&ann).unwrap().claimed_name().is_empty());
        assert_eq!(book.check_name("Commander", Some(&eve)), Ok(()));
        let record = book.players.get_mut(&ann).unwrap();
        (record.steam_id, record.steam_name) = (Some("1".into()), Some("anna_94".into()));
        book.index();
        assert_eq!(book.owner_of("Anna_94").unwrap().pubkey_hex, ann);
    }

    #[test]
    fn the_country_of_the_steam_account_beats_the_one_of_the_address() {
        let mut book = IdentityStore::in_memory();
        let ann = PlayerIdentity::generate().unwrap().pubkey_hex();
        let country = |book: &mut IdentityStore, by_address| {
            book.claim(&ann, "Ann", by_address).unwrap().unwrap().country_code
        };
        assert_eq!(country(&mut book, Some("DE")).as_deref(), Some("DE"));
        assert_eq!(country(&mut book, Some("PL")).as_deref(), Some("PL"), "without Steam the latest address counts");
        assert_eq!(country(&mut book, None).as_deref(), Some("PL"));
        for record in book.players.values_mut() {
            (record.steam_id, record.country_code) = (Some("1".into()), Some("SE".into()));
        }
        assert_eq!(country(&mut book, Some("DE")).as_deref(), Some("SE"));
        // Steam did not say.
        for record in book.players.values_mut() {
            record.country_code = None;
        }
        assert_eq!(country(&mut book, Some("DE")).as_deref(), Some("DE"));
    }

    #[test]
    fn a_player_key_signs_links_the_website_accepts() {
        let me = PlayerIdentity::generate().unwrap();
        let (now, sig) = (1_798_300_000, me.sign_link_proof(1_798_300_000));
        assert_eq!(poz2_version::verify_link_proof(&me.pubkey_hex(), now, &sig, now + 60), Ok(()));
        let other = PlayerIdentity::generate().unwrap();
        assert!(poz2_version::verify_link_proof(&other.pubkey_hex(), now, &sig, now).is_err());
    }

    /// `poz2-web` moves a name to a new key while the server runs.
    #[test]
    fn a_change_on_disk_takes_effect_and_is_never_overwritten() {
        let dir = temp_dir("book");
        let [old, new, bob] = [(); 3].map(|()| PlayerIdentity::generate().unwrap().pubkey_hex());
        let mut book = IdentityStore::load_in(&dir).unwrap();
        book.claim(&old, "Ann", None).unwrap().unwrap();
        assert!(!book.refresh().unwrap(), "its own writing is no news");

        let path = dir.join(IDENTITIES_FILE);
        let mut json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(json["schema"], IDENTITIES_SCHEMA);
        let fields: Vec<&str> = json["players"][&old].as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(
            fields,
            [
                "coh2_imported_elo",
                "coh2_imported_rank",
                "country_code",
                "display_name",
                "linked_at_epoch_secs",
                "player_id",
                "pubkey_hex",
                "revoked",
                "steam_id",
                "steam_name"
            ]
        );
        json["players"][&old]["revoked"] = true.into();
        json["players"][&new] = serde_json::json!({
            "pubkey_hex": new, "player_id": player_id_of(&new), "display_name": "Ann", "steam_id": "1",
            "steam_name": "ann on steam", "coh2_imported_rank": 12, "coh2_imported_elo": 1280, "country_code": null,
            "linked_at_epoch_secs": 5, "revoked": false
        });
        fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();

        // Even without a refresh of its own, a claim sees the news first and keeps it.
        book.claim(&bob, "Bob", None).unwrap().unwrap();
        assert_eq!(book.owner_of("ann").unwrap().pubkey_hex, new);
        assert_eq!(book.owner_of("ann").unwrap().coh2_imported_elo, Some(1280.0));
        assert!(book.claim(&old, "Ann", None).unwrap().unwrap_err().contains("replaced"));
        let back = IdentityStore::load_in(&dir).unwrap();
        assert_eq!(back.players, book.players);
        assert_eq!(back.len(), 3);

        // A file cut off half way keeps the book as it was, and is left alone.
        fs::write(&path, "{\"players\":").unwrap();
        assert!(book.refresh().is_err());
        assert!(book.claim(&bob, "Bobby", None).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{\"players\":");
        assert!(book.check_name("Ann", None).is_err());
        let _ = fs::remove_dir_all(dir);
    }
}
