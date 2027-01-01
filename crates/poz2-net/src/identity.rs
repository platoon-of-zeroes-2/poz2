//! Who a player is: an Ed25519 key per installation and the server's book of claimed names.
//!
//! A client keeps its secret key in `player_identity.key` ([`PlayerIdentity`]). The matchmaker
//! sends every connection a random challenge; a client that signs it
//! ([`PlayerIdentity::sign_challenge`]) is *verified* and holds its display name. Any number of
//! verified players may hold one name: they are told apart by their keys, and in front of people
//! by the tag made from it (`Ann#1234`, [`poz2_version::format_tag`]). A client that proves no key
//! plays on as before, under any name that no verified player holds: it has no tag, so nothing
//! would tell it from the player who does.
//!
//! The book is `identities.json` in the server's data folder ([`IdentityStore`]). `poz2-web`
//! writes the same file when somebody links Steam, or adds or removes one of their computers, so
//! the store rereads it whenever it changed on disk, and always before it writes.
//!
//! A player with a Steam account may play from several computers, each with a key of its own. The
//! **account** is the key that was linked first: its record, its player ID and its tag stay, and
//! [`IdentityRecord::linked_devices`] names the keys that may sign in to it
//! ([`IdentityStore::account_of`]). Everything else on the server (ladder, friends, messages,
//! parties) goes by the account's key. An added key also leaves a withdrawn record of its own
//! behind, with the same Steam account: what it had before finds its way to the account by that
//! ([`IdentityStore::successor_of`]), and a server from before shared accounts turns it away.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, anyhow, bail};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use poz2_version::release::{hex, sha256};
use poz2_version::{DEFAULT_PLAYER_NAME, is_default_player_name, split_tag, tag_is_of};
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
pub(crate) fn random_bytes<const N: usize>() -> anyhow::Result<[u8; N]> {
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
    poz2_version::player_id_from_pubkey(pubkey_hex)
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

/// Write `bytes` to a new file that only its owner can read. `false` when there is one already.
fn write_private(path: &Path, bytes: &[u8]) -> anyhow::Result<bool> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = match options.open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::AlreadyExists => return Ok(false),
        Err(err) => return Err(err).with_context(|| format!("write {}", path.display())),
    };
    file.write_all(bytes).and_then(|()| file.sync_all()).with_context(|| format!("write {}", path.display()))?;
    Ok(true)
}

/// Keep the key file `old`, which was at `path`, as `player_identity.key.bak`, or `.bak2` and so on
/// where that is taken.
fn back_up(path: &Path, old: &[u8]) -> anyhow::Result<PathBuf> {
    for n in 1..1_000 {
        let end = if n == 1 { "bak".to_string() } else { format!("bak{n}") };
        let backup = path.with_extension(format!("key.{end}"));
        if write_private(&backup, old)? {
            return Ok(backup);
        }
    }
    bail!("{} has too many old copies", path.display())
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
        write_private(path, Zeroizing::new(self.secret_hex().to_string() + "\n").as_bytes())
    }

    /// The secret key as its file has it, for [`crate::device_pairing`] to encrypt.
    pub(crate) fn secret_hex(&self) -> Zeroizing<String> {
        Zeroizing::new(hex(&*Zeroizing::new(self.key.to_bytes())))
    }

    pub(crate) fn from_secret_hex(text: &str) -> Option<Self> {
        let seed = Zeroizing::new(from_hex::<32>(text)?);
        Some(Self { key: SigningKey::from_bytes(&seed) })
    }

    /// Make this the key of the installation whose data folder is `dir`. The file that was there is
    /// kept beside it under a name of its own, which is returned; an older copy is never written
    /// over. Nothing changes when this is the key already.
    pub fn install_in(&self, dir: &Path) -> anyhow::Result<Option<PathBuf>> {
        let path = dir.join(IDENTITY_KEY_FILE);
        if Self::load(&path).ok().flatten().is_some_and(|old| old.pubkey_hex() == self.pubkey_hex()) {
            return Ok(None);
        }
        let old = match fs::read(&path) {
            Ok(old) => Some(Zeroizing::new(old)),
            Err(err) if err.kind() == ErrorKind::NotFound => None,
            Err(err) => return Err(err).with_context(|| format!("read {}", path.display())),
        };
        let backup = old.map(|old| back_up(&path, &old)).transpose()?;
        let fresh = dir.join(format!("{IDENTITY_KEY_FILE}.{}.tmp", hex(&random_bytes::<4>()?)));
        if !self.save_new(&fresh)? {
            bail!("{} is in the way", fresh.display());
        }
        if let Err(err) = fs::rename(&fresh, &path) {
            let _ = fs::remove_file(&fresh);
            return Err(err).with_context(|| format!("replace {}", path.display()));
        }
        Ok(backup)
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

/// Writes of [`LinkedDevice::last_seen_unix`] are at least this far apart: it is there to tell an
/// old computer from one in use, not to log every visit.
const SEEN_EVERY_SECS: u64 = 60 * 60;

/// One computer that may sign in to an account.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct LinkedDevice {
    pub pubkey_hex: String,
    /// What to call it in a list (`Windows PC`).
    #[serde(default)]
    pub label: String,
    /// In seconds since 1970; 0 when nobody knows.
    #[serde(default)]
    pub added_unix: u64,
    /// The last sign-in to the matchmaker, to the hour; 0 before the first.
    #[serde(default)]
    pub last_seen_unix: u64,
    /// Fields written by newer versions.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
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
    /// The computers that may sign in as this player. Empty until a second one is added, and then
    /// the player's own key is the only one; otherwise exactly these, whether or not that key is
    /// among them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub linked_devices: Vec<LinkedDevice>,
    /// Fields written by newer versions or `poz2-web` that this build preserves untouched.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl IdentityRecord {
    /// The keys that may sign in as this player.
    pub fn device_keys(&self) -> Vec<String> {
        let listed = self.linked_devices.iter().map(|device| &device.pubkey_hex);
        let own = self.linked_devices.is_empty().then_some(&self.pubkey_hex);
        let keys = own.into_iter().chain(listed).filter(|_| !self.revoked);
        keys.map(|key| key.trim().to_ascii_lowercase()).collect()
    }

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

/// What somebody hears whose key is good for nothing any more.
pub(crate) const KEY_WITHDRAWN: &str =
    "This player key was replaced by a newer one or removed from its account. Link Steam again to use this installation.";

fn unix_now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

/// How names are compared: without case and outer blanks.
pub(crate) fn name_key(name: &str) -> String {
    name.trim().to_lowercase()
}

/// The server's book of verified players, optionally backed by `identities.json`.
#[derive(Debug, Clone, Default)]
pub struct IdentityStore {
    path: Option<PathBuf>,
    players: BTreeMap<String, IdentityRecord>,
    /// Who holds a name: [`name_key`] to public keys, in the order of [`IdentityStore::holders_of`].
    names: BTreeMap<String, Vec<String>>,
    /// The account every listed computer belongs to: [`IdentityRecord::linked_devices`] the other
    /// way round.
    devices: BTreeMap<String, String>,
    /// Fields of the file itself that this build does not know.
    extra: BTreeMap<String, serde_json::Value>,
    stamp: Option<Stamp>,
    /// How often the file was read, see [`IdentityStore::revision`].
    revision: u64,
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
        (self.players, self.extra) = match now {
            None => Default::default(),
            Some(_) => {
                let bytes = fs::read(path).with_context(|| format!("read {}", path.display()))?;
                let file: IdentityFile =
                    serde_json::from_slice(&bytes).with_context(|| format!("parse {}", path.display()))?;
                if !file.schema.is_empty() && file.schema != IDENTITIES_SCHEMA {
                    bail!("{} has the schema {}, not {IDENTITIES_SCHEMA}", path.display(), file.schema);
                }
                let players = file.players.into_iter().map(|(key, record)| (key.to_ascii_lowercase(), record));
                (players.collect(), file.extra)
            }
        };
        self.stamp = now;
        self.revision += 1;
        self.index();
        Ok(true)
    }

    fn index(&mut self) {
        self.names.clear();
        self.devices.clear();
        for (account, record) in self.players.iter().filter(|(_, record)| !record.revoked) {
            for device in &record.linked_devices {
                // A key that plays on its own account belongs to nobody else's.
                let key = device.pubkey_hex.trim().to_ascii_lowercase();
                let own = key != *account && self.players.get(&key).is_some_and(|other| !other.revoked);
                if !own {
                    self.devices.entry(key).or_insert_with(|| account.clone());
                }
            }
        }
        for (key, record) in self.players.iter().filter(|(_, record)| !record.revoked) {
            let name = name_key(record.claimed_name());
            if !name.is_empty() {
                self.names.entry(name).or_default().push(key.clone());
            }
        }
        for holders in self.names.values_mut().filter(|holders| holders.len() > 1) {
            // By key already, and the sort is stable.
            holders.sort_by_key(|key| {
                let record = &self.players[key];
                (!record.steam_linked(), record.linked_at_epoch_secs)
            });
        }
    }

    pub fn get(&self, pubkey_hex: &str) -> Option<&IdentityRecord> {
        self.players.get(&pubkey_hex.trim().to_ascii_lowercase())
    }

    /// The player whoever proves `pubkey_hex` signs in as: the account the key was added to, else
    /// the key's own. `None` for a key nobody knows, and for one that was replaced or removed.
    pub fn account_of(&self, pubkey_hex: &str) -> Option<&IdentityRecord> {
        self.players.get(self.account_key_of(pubkey_hex)?)
    }

    /// The key of [`Self::account_of`].
    pub fn account_key_of(&self, pubkey_hex: &str) -> Option<&str> {
        let key = pubkey_hex.trim().to_ascii_lowercase();
        let account = self.devices.get_key_value(&key).map(|(_, account)| account);
        let own = || self.players.get_key_value(&key).filter(|(_, r)| !r.revoked && r.linked_devices.is_empty());
        account.or_else(|| own().map(|(key, _)| key)).map(String::as_str)
    }

    /// Changes whenever somebody else wrote the file: only `poz2-web` moves keys.
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// Every key whose player goes by another one now, and that one: added computers, and keys a
    /// newer one of the same Steam account took over from. What is kept under the first belongs to
    /// the second.
    pub fn moved_keys(&self) -> BTreeMap<String, String> {
        let mut by_steam: BTreeMap<&str, &str> = BTreeMap::new();
        for (key, record) in self.players.iter().filter(|(_, record)| !record.revoked) {
            if let Some(steam) = record.steam_id.as_deref() {
                by_steam.entry(steam).or_insert(key);
            }
        }
        let withdrawn = self.players.iter().filter(|(_, record)| record.revoked).filter_map(|(key, record)| {
            let account = by_steam.get(record.steam_id.as_deref()?)?;
            Some((key.clone(), (*account).to_string()))
        });
        let mut moved: BTreeMap<String, String> = withdrawn.collect();
        moved.extend(self.devices.iter().filter(|(key, account)| key != account).map(|(k, a)| (k.clone(), a.clone())));
        moved
    }

    /// The verified players who hold `name`: those with a Steam account first, whoever linked it
    /// earliest before the others.
    pub fn holders_of(&self, name: &str) -> impl Iterator<Item = &IdentityRecord> {
        self.names.get(&name_key(name)).into_iter().flatten().filter_map(|key| self.players.get(key))
    }

    /// The verified player who holds `name`, if nobody else does.
    pub fn owner_of(&self, name: &str) -> Option<&IdentityRecord> {
        let mut holders = self.holders_of(name);
        holders.next().filter(|_| holders.next().is_none())
    }

    /// The verified players `text` can mean: with a tag (`Ann#1234`) the one it belongs to, else
    /// everybody who holds the name. A `#` that begins no tag of a known player is part of the name.
    pub fn find(&self, text: &str) -> Vec<&IdentityRecord> {
        if let Some((name, tag)) = split_tag(text) {
            let tagged: Vec<_> = self.holders_of(name).filter(|record| tag_is_of(&tag, &record.pubkey_hex)).collect();
            if !tagged.is_empty() {
                return tagged;
            }
        }
        self.holders_of(text).collect()
    }

    /// The account's key of the player whose key `pubkey_hex` is another one: it was added to the
    /// account, or replaced by a newer key of the same Steam account. `None` for an account's own.
    pub fn successor_of(&self, pubkey_hex: &str) -> Option<&str> {
        let key = pubkey_hex.trim().to_ascii_lowercase();
        if let Some(account) = self.devices.get(&key) {
            return Some(account.as_str()).filter(|account| *account != key);
        }
        let old = self.get(pubkey_hex).filter(|record| record.revoked)?;
        let account = old.steam_id.as_ref()?;
        let mut active = self.players.iter().filter(|(_, record)| !record.revoked && record.steam_id.as_ref() == Some(account));
        active.next().map(|(key, _)| key.as_str())
    }

    /// Whether whoever proved `pubkey_hex` (`None`: somebody who proved no key) may play as `name`.
    /// Everybody with a good key may, whoever else has the name; without one, only under a name
    /// that no verified player holds or could be taken for by its tag. `Err` is what to tell them.
    pub fn check_name(&self, name: &str, pubkey_hex: Option<&str>) -> Result<(), String> {
        let good = |key: &str| self.get(key).is_none_or(|record| !record.revoked);
        if pubkey_hex.is_some_and(good) || self.find(name).is_empty() {
            return Ok(());
        }
        Err(format!(
            "The name \"{}\" is claimed by a verified player, and your game has not proved a player key. Pick another \
             name, or connect to the server again.",
            name.trim()
        ))
    }

    /// Give `display_name` to the player who proved `pubkey_hex`, and save. The record returned is
    /// that of their account ([`Self::account_of`]). It does not matter who else holds the name. The outer error is trouble with the file, the inner one what to
    /// tell the player.
    pub fn claim(
        &mut self,
        pubkey_hex: &str,
        display_name: &str,
        country_code: Option<&str>,
    ) -> anyhow::Result<Result<IdentityRecord, String>> {
        let _lock = self.path.as_deref().map(IdentityLock::acquire).transpose()?;
        self.refresh()?;
        let Some(device) = normalize_pubkey(pubkey_hex) else {
            return Ok(Err("That is not a player key.".into()));
        };
        let key = self.devices.get(&device).unwrap_or(&device).clone();
        let Some(player_id) = player_id_of(&key) else {
            return Ok(Err("That is not a player key.".into()));
        };
        let old = self.players.get(&key).cloned();
        if old.is_some() && self.account_of(&device).is_none() {
            return Ok(Err(KEY_WITHDRAWN.into()));
        }
        if display_name.trim().is_empty() {
            return Ok(Err("Pick a player name first.".into()));
        }
        if is_default_player_name(display_name) {
            return Ok(Err(format!(
                "\"{DEFAULT_PLAYER_NAME}\" is the name everybody starts with, so nobody can register it. Pick a name of your own."
            )));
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
        let now = unix_now();
        let listed = record.linked_devices.iter_mut().find(|listed| listed.pubkey_hex.eq_ignore_ascii_case(&device));
        if let Some(listed) = listed.filter(|listed| now.saturating_sub(listed.last_seen_unix) >= SEEN_EVERY_SECS) {
            listed.last_seen_unix = now;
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
            extra: self.extra.clone(),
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
    fn a_key_from_another_computer_takes_over_and_the_old_one_is_kept() {
        let dir = temp_dir("install");
        let [old, new, newer] = [(); 3].map(|()| PlayerIdentity::generate().unwrap());
        assert_eq!(new.install_in(&dir).unwrap(), None, "there was none");
        assert_eq!(new.install_in(&dir).unwrap(), None, "it is the key already");
        fs::remove_dir_all(&dir).unwrap();

        old.save_new(&dir.join(IDENTITY_KEY_FILE)).unwrap();
        let first = new.install_in(&dir).unwrap().unwrap();
        let second = newer.install_in(&dir).unwrap().unwrap();
        assert_eq!(first.file_name().unwrap(), "player_identity.key.bak");
        let holds = |path: &Path| PlayerIdentity::load(path).unwrap().unwrap().pubkey_hex();
        assert_eq!(holds(&dir.join(IDENTITY_KEY_FILE)), newer.pubkey_hex());
        assert_eq!((holds(&first), holds(&second)), (old.pubkey_hex(), new.pubkey_hex()), "no copy is written over");
        #[cfg(unix)]
        for file in fs::read_dir(&dir).unwrap() {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(file.unwrap().metadata().unwrap().permissions().mode() & 0o777, 0o600);
        }
        // A damaged file is somebody's all the same.
        fs::write(dir.join(IDENTITY_KEY_FILE), "oops").unwrap();
        let third = old.install_in(&dir).unwrap().unwrap();
        assert_eq!(fs::read_to_string(third).unwrap(), "oops");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 4, "no temporary file is left");
        let _ = fs::remove_dir_all(dir);
    }

    /// A book in which Ann has added `laptop` to the account of `pc`, as `poz2-web` writes it.
    fn shared_account(pc: &str, laptop: &str) -> serde_json::Value {
        let device = |key: &str, label: &str| serde_json::json!({ "pubkey_hex": key, "label": label, "added_unix": 5, "later": 1 });
        serde_json::json!({ "schema": IDENTITIES_SCHEMA, "players": {
            pc: { "pubkey_hex": pc, "player_id": player_id_of(pc), "display_name": "Ann", "steam_id": "1",
                "coh2_imported_elo": 1280.0, "linked_devices": [device(pc, "Windows PC"), device(laptop, "Linux PC")] },
            laptop: { "pubkey_hex": laptop, "player_id": player_id_of(laptop), "display_name": "Annie", "steam_id": "1", "revoked": true },
        }})
    }

    #[test]
    fn every_computer_of_an_account_is_the_same_player() {
        let dir = temp_dir("devices");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(IDENTITIES_FILE);
        let [pc, laptop, eve] = [(); 3].map(|()| PlayerIdentity::generate().unwrap().pubkey_hex());
        fs::write(&path, shared_account(&pc, &laptop).to_string()).unwrap();
        let mut book = IdentityStore::load_in(&dir).unwrap();

        for key in [&pc, &laptop, &laptop.to_uppercase()] {
            assert_eq!(book.account_of(key).unwrap().pubkey_hex, pc);
            let record = book.claim(key, "Ann", None).unwrap().unwrap();
            assert_eq!((&record.pubkey_hex, Some(&record.player_id)), (&pc, player_id_of(&pc).as_ref()), "one ID, and so one tag");
            assert_eq!(record.coh2_imported_elo, Some(1280.0));
        }
        assert_eq!(book.holders_of("Ann").count(), 1);
        assert_eq!((book.successor_of(&laptop), book.successor_of(&pc)), (Some(pc.as_str()), None));
        assert_eq!(book.moved_keys(), BTreeMap::from([(laptop.clone(), pc.clone())]));
        assert_eq!(book.get(&pc).unwrap().device_keys(), [pc.clone(), laptop.clone()]);

        // The visit is noted, once an hour, and what a newer version wrote stays.
        let seen = |book: &IdentityStore| book.get(&pc).unwrap().linked_devices.iter().map(|d| d.last_seen_unix).collect::<Vec<_>>();
        assert!(seen(&book).iter().all(|at| *at > 5));
        let written = fs::read_to_string(&path).unwrap();
        book.claim(&laptop, "Ann", None).unwrap().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), written);
        assert!(written.contains("\"later\": 1"));

        // A name chosen on one is the name on both, and a stranger is a stranger.
        book.claim(&laptop, "Anna", None).unwrap().unwrap();
        assert_eq!(book.get(&pc).unwrap().display_name, "Anna");
        assert!(book.account_of(&eve).is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_removed_computer_is_out_and_the_account_stays() {
        let dir = temp_dir("removed");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(IDENTITIES_FILE);
        let [pc, laptop] = [(); 2].map(|()| PlayerIdentity::generate().unwrap().pubkey_hex());
        // The one that gave the account its ID is as good to remove as any other.
        for (gone, left) in [(&laptop, &pc), (&pc, &laptop)] {
            let mut file = shared_account(&pc, &laptop);
            fs::write(&path, file.to_string()).unwrap();
            let mut book = IdentityStore::load_in(&dir).unwrap();
            book.claim(gone, "Ann", None).unwrap().unwrap();
            let devices = file["players"][&pc]["linked_devices"].as_array_mut().unwrap();
            devices.retain(|device| device["pubkey_hex"] != **gone);
            fs::write(&path, file.to_string()).unwrap();
            assert!(book.claim(gone, "Ann", None).unwrap().unwrap_err().contains("removed from its account"));
            assert!(book.account_of(gone).is_none());
            assert_eq!(book.claim(left, "Ann", None).unwrap().unwrap().player_id, player_id_of(&pc).unwrap());
            assert_eq!(book.owner_of("Ann").unwrap().pubkey_hex, pc);
            // What it played before is still the player's.
            assert_eq!(book.successor_of(&laptop), Some(pc.as_str()));
        }
        let _ = fs::remove_dir_all(dir);
    }

    /// Whoever could write a stranger's key into a list must not take the stranger's account.
    #[test]
    fn a_key_with_an_account_of_its_own_belongs_to_nobody_else() {
        let dir = temp_dir("own-account");
        fs::create_dir_all(&dir).unwrap();
        let [pc, bob] = [(); 2].map(|()| PlayerIdentity::generate().unwrap().pubkey_hex());
        let mut file = shared_account(&pc, &bob);
        file["players"][&bob]["revoked"] = false.into();
        fs::write(dir.join(IDENTITIES_FILE), file.to_string()).unwrap();
        let book = IdentityStore::load_in(&dir).unwrap();
        assert_eq!(book.account_of(&bob).unwrap().pubkey_hex, bob);
        assert_eq!((book.successor_of(&bob), book.moved_keys().len()), (None, 0));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_claimed_name_is_for_everybody_with_a_key() {
        let mut book = IdentityStore::in_memory();
        let [ann, eve, cid] = [(); 3].map(|()| PlayerIdentity::generate().unwrap().pubkey_hex());
        assert_eq!(book.check_name("Ann", None), Ok(()));
        let record = book.claim(&ann, " Ann ", Some("DE")).unwrap().unwrap();
        assert_eq!((record.display_name.as_str(), record.country_code.as_deref()), ("Ann", Some("DE")));
        assert!(!record.steam_linked());
        assert_eq!(book.owner_of("ANN").unwrap().pubkey_hex, ann);
        // Without a key nothing would tell them from Ann.
        assert!(book.check_name("aNN ", None).unwrap_err().contains("claimed by a verified player"));
        assert!(book.check_name(&poz2_version::format_tag("Ann", &ann), None).is_err(), "nor from her tag");
        assert_eq!(book.check_name("ann", Some(&ann.to_uppercase())), Ok(()));
        assert_eq!(book.check_name("ann", Some(&eve)), Ok(()));

        // Two unlinked players with one name.
        book.claim(&eve, "ANN", None).unwrap().unwrap();
        assert_eq!((book.len(), book.holders_of("ann").count()), (2, 2));
        assert_eq!(book.get(&ann).unwrap().display_name, "Ann", "nothing happened to the first");
        assert!(book.owner_of("ann").is_none(), "neither is the only one");
        // And two linked ones, who come first, the earliest before the others.
        book.claim(&cid, "Ann", None).unwrap().unwrap();
        for (key, at) in [(&eve, 20), (&cid, 10)] {
            let record = book.players.get_mut(key).unwrap();
            (record.steam_id, record.linked_at_epoch_secs) = (Some(at.to_string()), at);
        }
        book.index();
        let holders: Vec<&str> = book.holders_of("Ann").map(|record| record.pubkey_hex.as_str()).collect();
        assert_eq!(holders, [&cid, &eve, &ann]);

        // A new name leaves the others alone.
        book.claim(&ann, "Anna", None).unwrap().unwrap();
        assert_eq!(book.owner_of("anna").unwrap().country_code.as_deref(), Some("DE"));
        assert_eq!(book.holders_of("ann").count(), 2);
        assert!(book.claim("nonsense", "X", None).unwrap().is_err());
        assert!(book.claim(&eve, "  ", None).unwrap().is_err());
    }

    #[test]
    fn a_tag_finds_one_of_several() {
        let mut book = IdentityStore::in_memory();
        let [ann, eve, odd] = [1u8, 2, 3].map(|n| PlayerIdentity { key: SigningKey::from_bytes(&[n; 32]) }.pubkey_hex());
        let tag = |name: &str, key: &str| poz2_version::format_tag(name, key);
        book.claim(&ann, "Ann", None).unwrap().unwrap();
        let found = |book: &IdentityStore, text: &str| -> Vec<String> {
            book.find(text).into_iter().map(|record| record.pubkey_hex.clone()).collect()
        };
        assert_eq!(found(&book, " ann "), std::slice::from_ref(&ann), "a name nobody shares needs no tag");
        assert_eq!(found(&book, &tag("aNN", &ann)), std::slice::from_ref(&ann), "and takes one");
        book.claim(&eve, "ann", None).unwrap().unwrap();
        assert_eq!(found(&book, "Ann").len(), 2);
        assert_eq!(found(&book, &tag("ANN ", &eve)), std::slice::from_ref(&eve));
        assert_eq!(found(&book, &format!(" Ann # {} ", player_id_of(&ann).unwrap().to_uppercase())), std::slice::from_ref(&ann));
        for nobody in ["Ann#", "Ann#12", "Ann#abcd", "Bob", &tag("Bob", &ann), &tag("Ann", &odd)] {
            assert!(found(&book, nobody).is_empty(), "{nobody}");
        }
        // Names with a # in them, one of them made to look like Ann's tag.
        let fake = tag("Ann", &ann);
        for name in ["C#dev", "#1 Fan", "Odd#0000", &fake] {
            book.claim(&odd, name, None).unwrap().unwrap();
            assert_eq!(found(&book, &tag(name, &odd)), std::slice::from_ref(&odd), "{name}");
            let bare = if name == fake { &ann } else { &odd };
            assert_eq!(found(&book, name), std::slice::from_ref(bare), "{name}");
        }
    }

    /// As `poz2-server` v0.98 and `poz2-web` left it, without any newer field.
    #[test]
    fn a_book_of_before_shared_names_loads_and_keeps_everything() {
        let dir = temp_dir("old-book");
        fs::create_dir_all(&dir).unwrap();
        let [ann, bob, eve] = [(); 3].map(|()| PlayerIdentity::generate().unwrap().pubkey_hex());
        let file = serde_json::json!({ "schema": IDENTITIES_SCHEMA, "note": 7, "players": {
            &ann: { "pubkey_hex": ann, "display_name": "Ann", "steam_id": "1", "coh2_boards": [1, 2] },
            &bob: { "pubkey_hex": bob, "display_name": "Bob" },
        }});
        let path = dir.join(IDENTITIES_FILE);
        fs::write(&path, file.to_string()).unwrap();
        let mut book = IdentityStore::load_in(&dir).unwrap();
        assert!(book.owner_of("ann").unwrap().steam_linked() && book.owner_of("bob").is_some());
        assert_eq!(fs::read_to_string(&path).unwrap(), file.to_string(), "reading changes nothing");
        book.claim(&eve, "Ann", None).unwrap().unwrap();
        let after: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!((&after["note"], &after["players"][&ann]["coh2_boards"]), (&7.into(), &serde_json::json!([1, 2])));
        assert_eq!(after["players"].as_object().unwrap().len(), 3, "every key is still there");
        let _ = fs::remove_dir_all(dir);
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
        assert!(book.holders_of("Commander").next().is_none() && book.get(&ann).unwrap().claimed_name().is_empty());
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
        assert!(book.check_name("Ann", Some(&old)).is_err(), "a withdrawn key is no key");
        assert_eq!((book.successor_of(&old), book.successor_of(&new)), (None, None), "no Steam account names the owner");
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
