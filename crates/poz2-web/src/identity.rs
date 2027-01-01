//! Which Steam account owns which player key, kept in `<ladder-dir>/identities.json`.
//!
//! A player is an Ed25519 public key made by the game client. Linking it to a Steam account
//! shows the player as verified, and lets the owner play from further computers, each with a key of
//! its own: signing in with the same Steam account adds the computer to the **account**. That is the
//! record of the key linked first. It stays, and with it the player ID, the tag and the rating;
//! [`Identity::linked_devices`] names the keys that may play as it. A computer that is lost is taken
//! off the list by signing in with Steam and removing it ([`Identities::remove_device`]).
//! `poz2-server` reads and writes the same file, so fields this side does not know are kept as they
//! are.
//!
//! A display name belongs to nobody alone. Any number of keys may have the same one, linked or
//! not, and `Name#1234` ([`poz2_version::format_tag`]) tells them apart.
//!
//! Public keys are not secret, so a key that already belongs to one Steam account is never
//! handed to another: anyone could otherwise relink a stranger's key. For the same reason a key
//! joins an account only with a signature of its own ([`SignIn::key_proven`]): what it had goes to
//! the account with it, its friends and messages too. A first link without a signature is good for
//! the name and the CoH2 record, but no computer is added to it ([`Identity::link_unproven`]).

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[cfg(test)]
use poz2_version::release::hex;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::ladder::{Cached, MAX_NAME};
use crate::steam::{Coh2Board, Coh2Match, Standings};
use crate::store::write_atomic;

pub const IDENTITIES_FILE: &str = "identities.json";
pub const SCHEMA: &str = "poz2.identities.v1";

fn schema() -> String {
    SCHEMA.into()
}

/// A missing field or a `null` reads as the default.
fn or_default<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(d: D) -> Result<T, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

/// Computers on one account at most.
pub const MAX_DEVICES: usize = 10;
/// What a computer is called that nobody told us about.
const SOME_COMPUTER: &str = "Computer";

/// One computer that may play as an account.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LinkedDevice {
    #[serde(default, deserialize_with = "or_default")]
    pub pubkey_hex: String,
    #[serde(default, deserialize_with = "or_default")]
    pub label: String,
    /// Seconds since 1970; 0 when nobody knows.
    #[serde(default, deserialize_with = "or_default")]
    pub added_unix: u64,
    /// Written by `poz2-server`, to the hour; 0 before the first sign-in there.
    #[serde(default, deserialize_with = "or_default")]
    pub last_seen_unix: u64,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl LinkedDevice {
    /// What the pages call the computer's key: its own player ID.
    pub fn id(&self) -> String {
        player_id(&self.pubkey_hex).unwrap_or_default()
    }
}

/// One player key. Empty optional fields are left out of the file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Identity {
    #[serde(default, deserialize_with = "or_default")]
    pub pubkey_hex: String,
    #[serde(default, deserialize_with = "or_default")]
    pub player_id: String,
    #[serde(default, deserialize_with = "or_default")]
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steam_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steam_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coh2_imported_rank: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coh2_imported_elo: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country_code: Option<String>,
    /// The CoH2 automatch boards as of the last linking.
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "Vec::is_empty")]
    pub coh2_boards: Vec<Coh2Board>,
    /// The latest CoH2 matches as of the last linking, newest first.
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "Vec::is_empty")]
    pub coh2_recent_matches: Vec<Coh2Match>,
    #[serde(default, deserialize_with = "or_default")]
    pub linked_at_epoch_secs: u64,
    /// The key is no player of its own any more: it was added to an account, or is replaced.
    #[serde(default, deserialize_with = "or_default")]
    pub revoked: bool,
    /// The computers that may play as this player. Empty until a second one is added, and then the
    /// record's own key is the only one; otherwise exactly these (as `poz2-server` has it).
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "Vec::is_empty")]
    pub linked_devices: Vec<LinkedDevice>,
    /// Whoever linked this key never showed that it is theirs. Left out for links from before this
    /// was written down.
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "std::ops::Not::not")]
    pub link_unproven: bool,
    /// Fields this version does not know.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Identity {
    fn steam(&self) -> Option<&str> {
        self.steam_id.as_deref().filter(|id| !id.is_empty())
    }

    /// In use, and proven to belong to a Steam account.
    pub fn verified(&self) -> bool {
        !self.revoked && self.steam().is_some()
    }

    /// The name this player goes by: the display name, else the one from Steam, else `""`. The
    /// game's default name is nobody's (as `poz2-server` has it).
    pub fn claimed_name(&self) -> &str {
        let names = [self.display_name.as_str(), self.steam_name.as_deref().unwrap_or("")];
        let own = |name: &&str| !matches!(name_key(name), key if key.is_empty() || key == name_key(DEFAULT_NAME));
        names.into_iter().find(own).unwrap_or("")
    }

    /// The computers that may play as this player, the only one of a player without a list too.
    pub fn devices(&self) -> Vec<LinkedDevice> {
        if !self.linked_devices.is_empty() {
            return self.linked_devices.clone();
        }
        vec![LinkedDevice {
            pubkey_hex: self.pubkey_hex.clone(),
            label: "First computer".into(),
            added_unix: self.linked_at_epoch_secs,
            ..LinkedDevice::default()
        }]
    }

    /// The two-letter country, if it is one.
    pub fn country(&self) -> Option<String> {
        country(self.country_code.as_deref()?)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Identities {
    #[serde(default = "schema")]
    pub schema: String,
    /// By `pubkey_hex`.
    #[serde(default)]
    pub players: BTreeMap<String, Identity>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for Identities {
    fn default() -> Self {
        Self { schema: schema(), players: BTreeMap::new(), extra: Map::new() }
    }
}

/// `text` as an upper-case two-letter country code.
pub fn country(text: &str) -> Option<String> {
    (text.len() == 2 && text.bytes().all(|b| b.is_ascii_alphabetic())).then(|| text.to_ascii_uppercase())
}

/// 64 lower-case hex digits.
pub fn valid_pubkey(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The public player ID: the first 16 hex digits of the raw key's SHA-256.
pub fn player_id(pubkey_hex: &str) -> Option<String> {
    poz2_version::player_id_from_pubkey(pubkey_hex)
}

/// Characters that show nothing or reorder text, so two names could look the same.
fn invisible(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}'
            | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

/// A display name of 1 to 32 visible characters with single spaces, or `None` if nothing is left.
pub fn clean_name(text: &str) -> Option<String> {
    let visible: String = text.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).filter(|c| !invisible(*c)).collect();
    let single = visible.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = single.chars().take(MAX_NAME).collect();
    let name = cut.trim_end();
    (!name.is_empty()).then(|| name.to_string())
}

/// What two names are compared by: case, spacing and invisible characters do not count.
pub fn name_key(name: &str) -> String {
    clean_name(name).unwrap_or_default().to_lowercase()
}

/// The name a game that was never told one plays under. It says nothing about a player, so
/// nobody is linked under it.
pub const DEFAULT_NAME: &str = poz2_version::DEFAULT_PLAYER_NAME;

/// The name of a player who has no other.
fn fallback_name(player_id: &str) -> String {
    format!("Player {player_id}")
}

/// Whether a player chose `name`: the game's default and our own stand-in are no choice.
pub fn chosen_name(name: &str, player_id: &str) -> bool {
    let key = name_key(name);
    !key.is_empty() && key != name_key(DEFAULT_NAME) && key != name_key(&fallback_name(player_id))
}

/// The Elo that shows as `rank` on the POZ2 ladder: rank 14 is 1540.
pub fn elo_of_rank(rank: u8) -> f64 {
    760.0 + 60.0 * f64::from(rank.clamp(1, 20) - 1)
}

/// A proven sign-in: Steam says the visitor owns `steam_id`.
#[derive(Debug, Clone, Copy)]
pub struct SignIn<'a> {
    pub pubkey_hex: &'a str,
    /// The display name the game sent or the player typed. [`DEFAULT_NAME`] counts as none.
    pub name: Option<&'a str>,
    /// The player wants to go by the Steam name; `name` is for when it is not known.
    pub use_steam_name: bool,
    pub steam_id: &'a str,
    /// The game signed for the key, so whoever signs in has it.
    pub key_proven: bool,
    /// What to call the computer in a list.
    pub device_label: Option<&'a str>,
    /// `None` when Relic did not answer or knows no such player.
    pub standings: Option<&'a Standings>,
    /// The latest CoH2 matches; empty when there are none or Relic did not answer.
    pub recent_matches: &'a [Coh2Match],
    pub now_epoch_secs: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Linked {
    /// The account.
    pub identity: Identity,
    /// The key was added to an account that there was already.
    pub joined: bool,
    /// Another player has the same name, so people need the tag to tell the two apart.
    pub name_shared: bool,
}

/// Why a proven Steam sign-in does not link the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkRefusal {
    /// The key already belongs to another Steam account.
    KeyTaken,
    /// The Steam account has a player already, and nothing shows that the key is the visitor's.
    Unproven,
    /// The account has [`MAX_DEVICES`].
    TooManyDevices,
}

/// Why a computer stays on the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveRefusal {
    /// There is no such computer on the account, or no account.
    NotThere,
    /// Without it nobody could play as the account.
    LastOne,
}

impl Identities {
    /// The keys in use whose player goes by `name`: those with a Steam account first, whoever
    /// linked it earliest before the others (the order of `poz2-server`).
    pub fn holders_of(&self, name: &str) -> Vec<&str> {
        let wanted = name_key(name);
        let named = self.players.iter().filter(|(_, p)| !p.revoked && !wanted.is_empty() && name_key(p.claimed_name()) == wanted);
        let mut holders: Vec<(&String, &Identity)> = named.collect();
        // By key already, and the sort is stable.
        holders.sort_by_key(|(_, p)| (!p.verified(), p.linked_at_epoch_secs));
        holders.into_iter().map(|(key, _)| key.as_str()).collect()
    }

    /// The account whose list has `pubkey_hex`, if it is in use. A key that is a player of its own is
    /// on nobody else's.
    fn listed_by(&self, pubkey_hex: &str) -> Option<(&str, &Identity)> {
        let own = self.players.get(pubkey_hex).is_some_and(|p| !p.revoked);
        let lists = |p: &Identity| p.linked_devices.iter().any(|device| device.pubkey_hex == pubkey_hex);
        let mut accounts = self.players.iter().filter(|(key, p)| !p.revoked && lists(p) && (!own || *key == pubkey_hex));
        accounts.next().map(|(key, p)| (key.as_str(), p))
    }

    /// The player whoever holds `pubkey_hex` plays as: the account it was added to, else its own.
    /// `None` for an unknown key and for one that was replaced or removed.
    pub fn account_of(&self, pubkey_hex: &str) -> Option<&Identity> {
        let own = || self.players.get(pubkey_hex).filter(|p| !p.revoked && p.linked_devices.is_empty());
        self.listed_by(pubkey_hex).map(|(_, p)| p).or_else(own)
    }

    /// The key of the account that `pubkey_hex` belongs to or belonged to, or itself without one.
    pub fn current_key<'a>(&'a self, pubkey_hex: &'a str) -> &'a str {
        let own = self.players.get(pubkey_hex);
        if own.is_some_and(|p| !p.revoked) {
            return pubkey_hex;
        }
        let listed = self.listed_by(pubkey_hex).map(|(account, _)| account);
        listed.or_else(|| self.player_of(own?.steam()?)).unwrap_or(pubkey_hex)
    }

    /// The key of the account this Steam account has.
    fn player_of(&self, steam_id: &str) -> Option<&str> {
        let theirs = self.players.iter().filter(|(_, p)| !p.revoked && p.steam() == Some(steam_id));
        theirs.max_by_key(|(_, p)| p.linked_at_epoch_secs).map(|(key, _)| key.as_str())
    }

    /// The account of a Steam account.
    pub fn of_steam(&self, steam_id: &str) -> Option<&Identity> {
        self.players.get(self.player_of(steam_id)?)
    }

    /// Link the key to the Steam account: as its player, or as one more computer of the player it
    /// has already.
    pub fn link(&mut self, by: &SignIn) -> Result<Linked, LinkRefusal> {
        let mut own = self.players.get(by.pubkey_hex).cloned().unwrap_or_default();
        if own.steam().is_some_and(|id| id != by.steam_id) {
            // Whoever has the key outranks somebody who only knew it.
            if !(own.link_unproven && by.key_proven) {
                return Err(LinkRefusal::KeyTaken);
            }
            own.unlink();
        }
        let account = self.player_of(by.steam_id).filter(|key| *key != by.pubkey_hex).map(str::to_string);
        if account.is_some() && !by.key_proven {
            return Err(LinkRefusal::Unproven);
        }
        // Nobody showed that the other key is the visitor's: it goes back to whoever has it.
        let account = account.filter(|key| {
            let Some(other) = self.players.get_mut(key).filter(|p| p.link_unproven) else { return true };
            other.unlink();
            false
        });
        let (key, identity) = match &account {
            Some(key) => (key.as_str(), self.with_device(&self.players[key], &own, by)?),
            None => (by.pubkey_hex, self.renewed(&own, by)?),
        };
        for (other, p) in &mut self.players {
            if other != key && p.steam() == Some(by.steam_id) {
                p.withdraw(by.steam_id);
            }
        }
        if account.is_some() {
            // `poz2-server` finds by this what the key had before, and one from before shared
            // accounts turns the key away rather than make it a player of its own.
            own.pubkey_hex = by.pubkey_hex.to_string();
            own.player_id = player_id(by.pubkey_hex).unwrap_or_default();
            own.withdraw(by.steam_id);
            self.players.insert(by.pubkey_hex.to_string(), own);
        }
        self.players.insert(key.to_string(), identity.clone());
        let name_shared = self.holders_of(&identity.display_name).iter().any(|holder| *holder != key);
        Ok(Linked { identity, joined: account.is_some(), name_shared })
    }

    /// The record `own` of the key itself, linked for the first time or again.
    fn renewed(&self, own: &Identity, by: &SignIn) -> Result<Identity, LinkRefusal> {
        let id = player_id(by.pubkey_hex).unwrap_or_default();
        let (held, asked, steam, steam_name) = names(own, &id, by);
        let wishes = if by.use_steam_name { [steam, asked, held] } else { [asked, held, steam] };
        let again = own.verified();
        let mut identity = Identity {
            pubkey_hex: by.pubkey_hex.to_string(),
            display_name: wishes.into_iter().flatten().next().unwrap_or_else(|| fallback_name(&id)),
            player_id: id,
            steam_id: Some(by.steam_id.to_string()),
            steam_name,
            linked_at_epoch_secs: by.now_epoch_secs,
            revoked: false,
            link_unproven: !by.key_proven && (!again || own.link_unproven),
            ..own.clone()
        };
        // The computer may have been removed, and this brings it back.
        if !identity.linked_devices.is_empty() {
            if !by.key_proven && identity.linked_devices.iter().all(|device| device.pubkey_hex != by.pubkey_hex) {
                return Err(LinkRefusal::Unproven);
            }
            add_device(&mut identity, by)?;
        }
        refresh_coh2(&mut identity, by);
        Ok(identity)
    }

    /// `account` with the key of `by`, whose own record is `own`, as one more computer.
    fn with_device(&self, account: &Identity, own: &Identity, by: &SignIn) -> Result<Identity, LinkRefusal> {
        let mut identity = account.clone();
        identity.linked_devices = account.devices();
        add_device(&mut identity, by)?;
        // The account keeps the name the player chose, which people know them by. Whoever never
        // chose one goes by their Steam name.
        let (held, asked, steam, steam_name) = names(account, &account.player_id, by);
        let wishes = if by.use_steam_name { [held, steam, asked] } else { [held, asked, steam] };
        identity.display_name = wishes.into_iter().flatten().next().unwrap_or_else(|| fallback_name(&account.player_id));
        identity.steam_name = steam_name;
        refresh_coh2(&mut identity, by);
        identity.country_code = identity.country_code.or_else(|| own.country_code.clone());
        Ok(identity)
    }

    /// Take the computer with this [`LinkedDevice::id`] off the account of `steam_id`. Returns the
    /// account as it is then.
    pub fn remove_device(&mut self, steam_id: &str, device_id: &str) -> Result<Identity, RemoveRefusal> {
        let key = self.player_of(steam_id).map(str::to_string).ok_or(RemoveRefusal::NotThere)?;
        let account = self.players.get_mut(&key).ok_or(RemoveRefusal::NotThere)?;
        let mut devices = account.devices();
        let at = devices.iter().position(|device| device.id() == device_id).ok_or(RemoveRefusal::NotThere)?;
        if devices.len() < 2 {
            return Err(RemoveRefusal::LastOne);
        }
        let gone = devices.remove(at);
        account.linked_devices = devices;
        let account = account.clone();
        if gone.pubkey_hex != key {
            let id = gone.id();
            let own = self.players.entry(gone.pubkey_hex.clone()).or_default();
            (own.pubkey_hex, own.player_id) = (gone.pubkey_hex, id);
            own.withdraw(steam_id);
        }
        Ok(account)
    }
}

impl Identity {
    /// The key is no player of its own from now on, but one of the player with this Steam account.
    fn withdraw(&mut self, steam_id: &str) {
        self.revoked = true;
        self.steam_id = Some(steam_id.to_string());
        self.link_unproven = false;
        self.linked_devices.clear();
        // The account has them; a second copy only makes the file longer.
        self.coh2_boards.clear();
        self.coh2_recent_matches.clear();
    }

    /// The key never was of this Steam account: take out everything that came with it.
    fn unlink(&mut self) {
        *self = Self {
            pubkey_hex: std::mem::take(&mut self.pubkey_hex),
            player_id: std::mem::take(&mut self.player_id),
            display_name: std::mem::take(&mut self.display_name),
            extra: std::mem::take(&mut self.extra),
            ..Self::default()
        };
    }
}

/// The names a player may go by: the one they chose before, the one the link asks for and the one on
/// Steam, each only if somebody chose it; and how they are called on Steam.
#[allow(clippy::type_complexity, reason = "four names, used in two places")]
fn names(base: &Identity, id: &str, by: &SignIn) -> (Option<String>, Option<String>, Option<String>, Option<String>) {
    let chosen = |name: &str| clean_name(name).filter(|n| chosen_name(n, id));
    let persona = by.standings.and_then(|s| clean_name(s.alias.as_deref()?));
    let steam_name = persona.or_else(|| base.steam_name.clone());
    // Somebody may be called "Commander" on Steam; the name is still nobody's here.
    let steam = steam_name.as_deref().and_then(chosen);
    (chosen(&base.display_name), by.name.and_then(chosen), steam, steam_name)
}

/// Bring what CoH2 says about the player up to date.
fn refresh_coh2(identity: &mut Identity, by: &SignIn) {
    // The imported standing is a starting point, so the first import stays.
    identity.coh2_imported_rank = identity.coh2_imported_rank.or_else(|| by.standings?.rank);
    identity.coh2_imported_elo = identity.coh2_imported_elo.or_else(|| identity.coh2_imported_rank.map(elo_of_rank));
    // The record is there to look at, so the newest counts; what cannot be had now stays.
    if let Some(standings) = by.standings {
        identity.coh2_boards.clone_from(&standings.boards);
        // Steam's country counts first, then the one `poz2-server` knows from the address.
        if let Some(country) = standings.country.as_deref().and_then(country) {
            identity.country_code = Some(country);
        }
    }
    if !by.recent_matches.is_empty() {
        identity.coh2_recent_matches = by.recent_matches.to_vec();
    }
}

/// Put the computer of `by` on the list, or its new name.
fn add_device(account: &mut Identity, by: &SignIn) -> Result<(), LinkRefusal> {
    let label = by.device_label.and_then(clean_name);
    if let Some(known) = account.linked_devices.iter_mut().find(|device| device.pubkey_hex == by.pubkey_hex) {
        known.label = label.unwrap_or_else(|| known.label.clone());
        return Ok(());
    }
    if account.linked_devices.len() >= MAX_DEVICES {
        return Err(LinkRefusal::TooManyDevices);
    }
    account.linked_devices.push(LinkedDevice {
        pubkey_hex: by.pubkey_hex.to_string(),
        label: label.unwrap_or_else(|| SOME_COMPUTER.into()),
        added_unix: by.now_epoch_secs,
        ..LinkedDevice::default()
    });
    Ok(())
}

/// `identities.json`, read again whenever it changes.
pub struct IdentityStore {
    path: PathBuf,
    cached: Cached<Identities>,
    writing: Mutex<()>,
}

/// Cross-process lockfile (`identities.json.lock`) shared with `poz2-server`.
struct IdentityLock(PathBuf);

impl IdentityLock {
    fn acquire(target: &Path) -> io::Result<Self> {
        if let Some(parent) = target.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let lock_path = target.with_extension("json.lock");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&lock_path) {
                Ok(mut f) => {
                    let _ = std::io::Write::write_fmt(&mut f, format_args!("{}\n", std::process::id()));
                    return Ok(Self(lock_path));
                }
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                    let stale = std::fs::metadata(&lock_path)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age > std::time::Duration::from_secs(30));
                    if stale {
                        let _ = std::fs::remove_file(&lock_path);
                        continue;
                    }
                    if std::time::Instant::now() >= deadline {
                        return Err(io::Error::new(io::ErrorKind::TimedOut, "identities.json lock busy"));
                    }
                    std::thread::sleep(std::time::Duration::from_millis(15));
                }
                Err(err) => return Err(err),
            }
        }
    }
}

impl Drop for IdentityLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

impl IdentityStore {
    pub fn new(server_data_dir: &Path) -> Self {
        let path = server_data_dir.join(IDENTITIES_FILE);
        Self { cached: Cached::new(path.clone()), path, writing: Mutex::new(()) }
    }

    /// Everyone known; nobody when there is no file yet.
    pub fn read(&self) -> io::Result<Arc<Identities>> {
        Ok(self.cached.read()?.unwrap_or_default())
    }

    /// Record a proven sign-in. A file that cannot be read, or is of a newer kind, is an
    /// error and stays as it is.
    pub fn link(&self, by: &SignIn) -> io::Result<Result<Linked, LinkRefusal>> {
        self.change(|all| all.link(by))
    }

    /// [`Identities::remove_device`], written down.
    pub fn remove_device(&self, steam_id: &str, device_id: &str) -> io::Result<Result<Identity, RemoveRefusal>> {
        self.change(|all| all.remove_device(steam_id, device_id))
    }

    /// Change the file as it is now. A refusal leaves it alone.
    fn change<T, E>(&self, edit: impl FnOnce(&mut Identities) -> Result<T, E>) -> io::Result<Result<T, E>> {
        let _one_at_a_time = self.writing.lock().unwrap_or_else(|e| e.into_inner());
        let _lock = IdentityLock::acquire(&self.path)?;
        let mut all: Identities = match std::fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Identities::default(),
            Err(e) => return Err(e),
        };
        if all.schema != SCHEMA {
            return Err(io::Error::other(format!("{IDENTITIES_FILE} is not {SCHEMA}")));
        }
        let changed = edit(&mut all);
        if changed.is_ok() {
            write_atomic(&self.path, &serde_json::to_vec_pretty(&all).map_err(io::Error::other)?)?;
        }
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANN: &str = "76561198000000001";
    const BO: &str = "76561198000000002";

    fn key(n: u8) -> String {
        hex(&[n; 32])
    }

    fn sign_in<'a>(pubkey_hex: &'a str, name: Option<&'a str>, steam_id: &'a str, standings: Option<&'a Standings>) -> SignIn<'a> {
        SignIn {
            pubkey_hex,
            name,
            use_steam_name: false,
            steam_id,
            key_proven: true,
            device_label: None,
            standings,
            recent_matches: &[],
            now_epoch_secs: 1_798_300_000,
        }
    }

    fn standings(alias: &str, rank: u8) -> Standings {
        Standings { alias: Some(alias.into()), country: Some("us".into()), rank: Some(rank), ..Standings::default() }
    }

    fn board(mode: &str, wins: u32) -> Coh2Board {
        Coh2Board { mode: mode.into(), army: "Soviet".into(), wins, ..Coh2Board::default() }
    }

    fn played(match_id: u64) -> Coh2Match {
        Coh2Match { match_id, map_name: "Langres".into(), mode: "1v1".into(), army: "Soviet".into(), won: true, ..Coh2Match::default() }
    }

    #[test]
    fn the_coh2_record_is_refreshed_kept_when_relic_is_silent_and_moves_with_the_player() {
        let mut all = Identities::default();
        let (a, b) = (key(1), key(2));
        let first = Standings { boards: vec![board("1v1", 5)], ..standings("Ann", 14) };
        let history = [played(2), played(1)];
        all.link(&SignIn { recent_matches: &history, ..sign_in(&a, Some("Ann"), ANN, Some(&first)) }).unwrap();
        assert_eq!((&all.players[&a].coh2_boards, all.players[&a].coh2_recent_matches.as_slice()), (&first.boards, &history[..]));

        // The standings came, the history did not.
        let second = Standings { boards: vec![board("1v1", 6), board("2v2", 1)], ..standings("Ann", 16) };
        all.link(&sign_in(&a, None, ANN, Some(&second))).unwrap();
        assert_eq!((&all.players[&a].coh2_boards, all.players[&a].coh2_recent_matches.as_slice()), (&second.boards, &history[..]));
        assert_eq!(all.players[&a].coh2_imported_rank, Some(14), "the starting rating stays");

        // A second computer while Relic is down altogether.
        let joined = all.link(&sign_in(&b, None, ANN, None)).unwrap();
        assert!(joined.joined);
        assert_eq!((&joined.identity.coh2_boards, joined.identity.coh2_recent_matches.as_slice()), (&second.boards, &history[..]));
        assert!(all.players[&b].revoked && all.players[&b].coh2_boards.is_empty() && all.players[&b].coh2_recent_matches.is_empty());
        assert_eq!(all.link(&sign_in(&a, None, ANN, None)).unwrap().identity.coh2_boards, second.boards);
    }

    #[test]
    fn records_from_before_the_coh2_import_still_read() {
        let old = serde_json::json!({ "schema": SCHEMA, "players": {
            key(1): { "pubkey_hex": key(1), "display_name": "Ann", "steam_id": ANN, "coh2_boards": null, "later": [1] },
            key(2): { "pubkey_hex": key(2), "coh2_boards": [{ "mode": "1v1", "wins": 3 }], "coh2_recent_matches": [{ "match_id": 7 }] },
        }});
        let all: Identities = serde_json::from_value(old).unwrap();
        assert!(all.players[&key(1)].coh2_boards.is_empty() && all.players[&key(1)].coh2_recent_matches.is_empty());
        assert_eq!((all.players[&key(2)].coh2_boards[0].wins, all.players[&key(2)].coh2_recent_matches[0].source.as_str()), (3, "coh2"));
        let back = serde_json::to_value(&all).unwrap();
        assert_eq!(back["players"][key(1)]["later"], serde_json::json!([1]));
        assert!(back["players"][key(1)].get("coh2_boards").is_none(), "empty lists stay out of the file");
    }

    #[test]
    fn keys_names_and_ranks_have_one_form() {
        assert!(valid_pubkey(&key(0xab)));
        for bad in ["", &key(0xab).to_uppercase(), &key(1)[1..], &format!("{}g", &key(1)[1..]), &"é".repeat(32)] {
            assert!(!valid_pubkey(bad), "{bad}");
        }
        // sha256 of 32 zero bytes.
        assert_eq!(player_id(&key(0)).unwrap(), "66687aadf862bd77");
        assert_eq!(clean_name("  Ann \t of\u{202e} \u{200b}Kiev\u{7} ").as_deref(), Some("Ann of Kiev"));
        assert_eq!(clean_name(" \u{200b}\n "), None);
        assert_eq!(clean_name(&"x".repeat(80)).unwrap().len(), 32);
        assert_eq!(name_key("ANN  of Kiev"), name_key("Ann of\u{200b} kiev"));
        assert_eq!((elo_of_rank(14), elo_of_rank(1), elo_of_rank(0), elo_of_rank(99)), (1540.0, 760.0, 760.0, 1900.0));
        assert_eq!((country("us").as_deref(), country("usa"), country("<b")), (Some("US"), None, None));
    }

    #[test]
    fn a_second_computer_joins_the_account_and_changes_nothing_about_it() {
        let mut all = Identities::default();
        let ranked = standings("AnnOnSteam", 14);
        let first = all.link(&sign_in(&key(1), Some("Ann"), ANN, Some(&ranked))).unwrap();
        assert!(!first.joined && first.identity.linked_devices.is_empty(), "one computer needs no list");

        // Relic does not answer this time, and the new client sends a default name.
        let (first_key, second_key) = (key(1), key(2));
        let later = SignIn { device_label: Some("Linux PC"), now_epoch_secs: 1_798_400_000, ..sign_in(&second_key, Some("Player"), ANN, None) };
        // It has played a while on its own.
        all.players.insert(key(2), Identity { display_name: "Annie".into(), country_code: Some("DE".into()), ..Identity::default() });
        let second = all.link(&later).unwrap();
        assert!(second.joined && !second.name_shared);
        let account = &all.players[&key(1)];
        assert_eq!(second.identity, *account);
        assert_eq!(Identity { linked_devices: Vec::new(), ..account.clone() }, first.identity, "name, ID, rank and country stay");
        let devices: Vec<_> = account.linked_devices.iter().map(|d| (d.pubkey_hex.clone(), d.label.as_str(), d.added_unix)).collect();
        assert_eq!(devices, [(key(1), "First computer", 1_798_300_000), (key(2), "Linux PC", 1_798_400_000)]);

        // The key itself is no player any more, and everybody finds the account by it.
        let added = &all.players[&key(2)];
        assert!(added.revoked && !added.verified() && added.steam() == Some(ANN) && added.display_name == "Annie");
        for n in [1, 2] {
            assert_eq!(all.account_of(&key(n)).unwrap().player_id, first.identity.player_id);
            assert_eq!(all.current_key(&key(n)), key(1));
        }
        assert_eq!((all.holders_of("Ann"), all.holders_of("Annie").len()), (vec![key(1).as_str()], 0));

        // Signing in again on either adds nothing; a better label replaces the old one.
        let again = SignIn { device_label: Some("Windows PC"), ..sign_in(&first_key, None, ANN, None) };
        assert!(!all.link(&again).unwrap().joined);
        assert!(all.link(&sign_in(&key(2), None, ANN, None)).unwrap().joined);
        let labels: Vec<&str> = all.players[&key(1)].linked_devices.iter().map(|d| d.label.as_str()).collect();
        assert_eq!(labels, ["Windows PC", "Linux PC"]);
        // Nobody else gets hold of either.
        for n in [1, 2] {
            assert_eq!(all.link(&sign_in(&key(n), None, BO, None)), Err(LinkRefusal::KeyTaken));
        }
    }

    #[test]
    fn a_computer_is_removed_and_comes_back_and_the_last_one_stays() {
        let mut all = Identities::default();
        let first = all.link(&sign_in(&key(1), Some("Ann"), ANN, None)).unwrap().identity;
        let id = |n: u8| player_id(&key(n)).unwrap();
        assert_eq!(all.remove_device(ANN, &id(1)), Err(RemoveRefusal::LastOne));
        assert_eq!(all.remove_device(BO, &id(1)), Err(RemoveRefusal::NotThere));
        all.link(&sign_in(&key(2), None, ANN, None)).unwrap();
        all.link(&sign_in(&key(3), None, BO, None)).unwrap();
        assert_eq!(all.remove_device(ANN, &id(3)), Err(RemoveRefusal::NotThere), "only one's own");

        // The first computer goes; the account it gave its ID to does not.
        let left = all.remove_device(ANN, &id(1)).unwrap();
        assert_eq!((left.player_id.as_str(), left.devices().len()), (first.player_id.as_str(), 1));
        assert!(all.account_of(&key(1)).is_none() && all.account_of(&key(2)).is_some_and(|p| p.player_id == first.player_id));
        assert_eq!((all.current_key(&key(1)), all.current_key(&key(2))), (key(1).as_str(), key(1).as_str()), "its rating is the account's");
        assert_eq!(all.remove_device(ANN, &id(2)), Err(RemoveRefusal::LastOne));
        assert_eq!(all.remove_device(ANN, &id(1)), Err(RemoveRefusal::NotThere));
        // Steam brings it back, and whoever has it has to be there.
        assert_eq!(all.link(&SignIn { key_proven: false, ..sign_in(&key(1), None, ANN, None) }), Err(LinkRefusal::Unproven));
        all.link(&sign_in(&key(1), None, ANN, None)).unwrap();
        assert!(all.account_of(&key(1)).is_some());

        let left = all.remove_device(ANN, &id(2)).unwrap();
        assert_eq!(left.devices().iter().map(LinkedDevice::id).collect::<Vec<_>>(), [id(1)]);
        assert!(all.account_of(&key(2)).is_none() && all.players[&key(2)].revoked);
        assert_eq!(all.current_key(&key(2)), key(1), "what it played is still Ann's");
        assert_eq!(all.link(&sign_in(&key(2), None, BO, None)), Err(LinkRefusal::KeyTaken));
    }

    #[test]
    fn an_account_has_ten_computers_at_most() {
        let mut all = Identities::default();
        for n in 1..=MAX_DEVICES as u8 {
            all.link(&sign_in(&key(n), None, ANN, None)).unwrap();
        }
        let before = all.clone();
        assert_eq!(all.link(&sign_in(&key(99), None, ANN, None)), Err(LinkRefusal::TooManyDevices));
        assert_eq!(all, before);
        assert!(all.link(&sign_in(&key(5), None, ANN, None)).is_ok(), "one that is on the list is no new one");
        all.remove_device(ANN, &player_id(&key(1)).unwrap()).unwrap();
        all.link(&sign_in(&key(99), None, ANN, None)).unwrap();
        assert_eq!(all.link(&sign_in(&key(1), None, ANN, None)), Err(LinkRefusal::TooManyDevices), "nor does the first one have a place");
    }

    /// Everybody who was ever in a match with somebody knows their key.
    #[test]
    fn nobody_gets_at_a_strangers_things_by_their_public_key() {
        let unproven = |n: u8, steam_id: &'static str| (key(n), steam_id);
        let link = |all: &mut Identities, (key, steam_id): (String, &str)| {
            all.link(&SignIn { key_proven: false, ..sign_in(&key, None, steam_id, None) }).map(|linked| linked.joined)
        };
        // Bo has an account and would like to add Ann's key to it.
        let mut all = Identities::default();
        all.players.insert(key(1), Identity { pubkey_hex: key(1), display_name: "Ann".into(), ..Identity::default() });
        all.link(&sign_in(&key(2), Some("Bo"), BO, None)).unwrap();
        let before = all.clone();
        assert_eq!(link(&mut all, unproven(1, BO)), Err(LinkRefusal::Unproven));
        assert_eq!(all, before);

        // Bo takes Ann's key first and then comes with one of their own.
        let mut all = Identities::default();
        all.players.insert(key(1), Identity { pubkey_hex: key(1), display_name: "Ann".into(), ..Identity::default() });
        assert_eq!(link(&mut all, unproven(1, BO)), Ok(false));
        assert!(all.players[&key(1)].link_unproven);
        let bo = all.link(&sign_in(&key(2), Some("Bo"), BO, None)).unwrap();
        assert!(!bo.joined && bo.identity.pubkey_hex == key(2) && bo.identity.display_name == "Bo");
        let ann = &all.players[&key(1)];
        assert!(!ann.revoked && ann.steam().is_none() && ann.display_name == "Ann", "Ann is who she was: {ann:?}");
        assert_eq!(all.current_key(&key(1)), key(1));

        // Or Ann comes, who has the key.
        let mut all = Identities::default();
        link(&mut all, unproven(1, BO)).unwrap();
        assert_eq!(link(&mut all, unproven(1, ANN)), Err(LinkRefusal::KeyTaken));
        let ann = all.link(&sign_in(&key(1), None, ANN, None)).unwrap().identity;
        assert!(ann.steam() == Some(ANN) && !ann.link_unproven);
        // Once proven it stays so, and nothing of it is in the file.
        assert_eq!(link(&mut all, unproven(1, ANN)), Ok(false));
        assert!(serde_json::to_value(&all).unwrap()["players"][key(1)].get("link_unproven").is_none());
    }

    /// As v0.99.3 left it: the newest key has the account, and the others were switched off.
    #[test]
    fn a_book_from_before_shared_accounts_needs_no_new_link() {
        let old = serde_json::json!({ "schema": SCHEMA, "players": {
            key(1): { "pubkey_hex": key(1), "display_name": "Ann", "steam_id": ANN, "linked_at_epoch_secs": 5, "revoked": true },
            key(2): { "pubkey_hex": key(2), "player_id": player_id(&key(2)), "display_name": "Ann", "steam_id": ANN,
                "linked_at_epoch_secs": 9, "revoked": false },
        }});
        let mut all: Identities = serde_json::from_value(old).unwrap();
        assert!(all.account_of(&key(2)).unwrap().verified() && all.account_of(&key(1)).is_none());
        assert_eq!(all.current_key(&key(1)), key(2));
        // The computer that was switched off comes back with one sign-in, and the other one stays.
        assert!(all.link(&sign_in(&key(1), None, ANN, None)).unwrap().joined);
        for n in [1, 2] {
            assert_eq!(all.account_of(&key(n)).unwrap().player_id, player_id(&key(2)).unwrap());
        }
    }

    #[test]
    fn whoever_never_chose_a_name_goes_by_the_steam_name() {
        let persona = standings(" Ann\u{200b}  on Steam", 14);
        for name in [None, Some(""), Some("Commander"), Some(" COMMANDER\u{200b} ")] {
            let mut all = Identities::default();
            let ann = all.link(&sign_in(&key(1), name, ANN, Some(&persona))).unwrap();
            assert_eq!((ann.identity.display_name.as_str(), ann.name_shared), ("Ann on Steam", false), "{name:?}");
        }
        // Linked as "Commander" by an earlier version: the next sign-in puts it right, on the
        // same key or a new one.
        for new in [key(1), key(2)] {
            let mut all: Identities = serde_json::from_value(serde_json::json!({ "players": { key(1): {
                "pubkey_hex": key(1), "display_name": "Commander", "steam_id": ANN, "steam_name": "Ann on Steam",
            }}}))
            .unwrap();
            assert_eq!(all.link(&sign_in(&new, Some("Commander"), ANN, Some(&persona))).unwrap().identity.display_name, "Ann on Steam");
        }
        // Relic is silent: a stand-in for now, and the Steam name as soon as it is known.
        let mut all = Identities::default();
        let bo = all.link(&sign_in(&key(3), Some("Commander"), BO, None)).unwrap().identity;
        assert_eq!(bo.display_name, format!("Player {}", bo.player_id));
        let bo = all.link(&sign_in(&key(3), None, BO, Some(&standings("Bo", 3)))).unwrap();
        assert_eq!((bo.identity.display_name.as_str(), bo.name_shared), ("Bo", false));
        // Without Relic the Steam name of last time will do.
        all.players.get_mut(&key(3)).unwrap().display_name = "Commander".into();
        assert_eq!(all.link(&sign_in(&key(3), None, BO, None)).unwrap().identity.display_name, "Bo");
    }

    #[test]
    fn nobody_is_linked_as_commander_not_even_by_their_steam_name() {
        let persona = standings(" COMMANDER ", 9);
        for (name, use_steam_name) in [(None, false), (Some("Commander"), false), (Some("commander"), true)] {
            let mut all = Identities::default();
            let ann = all.link(&SignIn { use_steam_name, ..sign_in(&key(1), name, ANN, Some(&persona)) }).unwrap();
            assert_eq!(ann.identity.display_name, format!("Player {}", ann.identity.player_id), "{name:?}");
            // A name of their own is theirs, whatever Steam calls them.
            let ann = all.link(&sign_in(&key(1), Some("Ann"), ANN, Some(&persona))).unwrap();
            assert_eq!(ann.identity.display_name, "Ann");
        }
    }

    #[test]
    fn the_steam_country_counts_before_the_one_of_the_address() {
        // What `poz2-server` wrote for a key that signed in from Germany.
        let known = || -> Identities {
            serde_json::from_value(serde_json::json!({ "players": { key(1): {
                "pubkey_hex": key(1), "display_name": "Ann", "country_code": "DE",
            }}}))
            .unwrap()
        };
        let linked = |standings: Option<&Standings>| known().link(&sign_in(&key(1), None, ANN, standings)).unwrap().identity.country();
        assert_eq!(known().players[&key(1)].country().as_deref(), Some("DE"), "shown without Steam, too");
        assert_eq!(linked(Some(&standings("Ann", 3))).as_deref(), Some("US"));
        assert_eq!(linked(Some(&Standings { country: None, ..standings("Ann", 3) })).as_deref(), Some("DE"));
        assert_eq!(linked(None).as_deref(), Some("DE"));
        // An account without a country: the address of the computer that joins says more than nothing.
        let mut all = known();
        all.link(&sign_in(&key(2), Some("Ann B"), ANN, None)).unwrap();
        assert_eq!(all.link(&sign_in(&key(1), None, ANN, None)).unwrap().identity.country().as_deref(), Some("DE"));
    }

    #[test]
    fn the_steam_name_is_taken_over_a_chosen_one_only_when_asked_for() {
        let mut all = Identities::default();
        let persona = standings("AnnOnSteam", 14);
        let mut name_of = |key: &str, name, use_steam_name, standings| {
            let by = SignIn { use_steam_name, ..sign_in(key, name, ANN, standings) };
            all.link(&by).unwrap().identity.display_name
        };
        assert_eq!(name_of(&key(1), Some("Ann"), true, None), "Ann", "for want of the Steam name");
        assert_eq!(name_of(&key(1), None, false, Some(&persona)), "Ann", "a refresh renames nobody");
        assert_eq!(name_of(&key(1), Some("Ann"), true, Some(&persona)), "AnnOnSteam");
        assert_eq!(name_of(&key(1), Some("Ann"), false, Some(&persona)), "Ann");
        assert_eq!(name_of(&key(2), Some("Anna"), true, Some(&persona)), "Ann", "a second computer keeps the name");
        // Somebody else has the Steam name, which is no reason to go without.
        let (bo_key, taken) = (key(3), standings("ann", 3));
        let bo = SignIn { use_steam_name: true, ..sign_in(&bo_key, Some("Bo"), BO, Some(&taken)) };
        let bo = all.link(&bo).unwrap();
        assert_eq!((bo.identity.display_name.as_str(), bo.name_shared), ("ann", true));
    }

    #[test]
    fn a_name_is_for_everybody_and_a_key_for_its_owner() {
        let mut all = Identities::default();
        all.link(&sign_in(&key(1), Some("Ann"), ANN, None)).unwrap();
        let before = all.clone();
        assert_eq!(all.link(&sign_in(&key(1), Some("Bo"), BO, None)), Err(LinkRefusal::KeyTaken));
        assert_eq!(all, before, "a refusal changes nothing");

        // Two Steam accounts, one name.
        let persona = standings("Bo", 3);
        let bo = all.link(&SignIn { now_epoch_secs: 1_798_300_001, ..sign_in(&key(2), Some(" a\u{200b}NN "), BO, Some(&persona)) });
        let bo = bo.unwrap();
        assert_eq!((bo.identity.display_name.as_str(), bo.name_shared), ("aNN", true));
        assert_eq!(all.players[&key(1)], before.players[&key(1)], "the first one notices nothing");
        assert_eq!(all.holders_of("ANN "), [&key(1), &key(2)], "whoever linked first comes first");
        // Whoever moves to another name leaves the other one alone with this.
        assert!(!all.link(&sign_in(&key(1), Some("Anna"), ANN, None)).unwrap().name_shared);
        assert!(!all.link(&sign_in(&key(2), Some("Ann"), BO, None)).unwrap().name_shared);
        // An added key counts for nobody, not even for its owner's account.
        let ann = all.link(&sign_in(&key(3), None, ANN, None)).unwrap();
        assert_eq!((ann.identity.display_name.as_str(), ann.name_shared), ("Anna", false));
        assert_eq!((all.current_key(&key(1)), all.current_key(&key(2))), (key(1).as_str(), key(2).as_str()));
        assert_eq!(all.current_key(&key(3)), key(1));
    }

    #[test]
    fn an_unlinked_key_with_the_name_stops_nobody() {
        let mut all: Identities = serde_json::from_value(serde_json::json!({
            "players": { key(1): { "display_name": "Ann", "steam_id": null, "revoked": null } }
        }))
        .unwrap();
        assert!(!all.players[&key(1)].verified());
        let bo = all.link(&sign_in(&key(2), Some("Ann"), BO, None)).unwrap();
        assert_eq!((bo.identity.display_name.as_str(), bo.name_shared), ("Ann", true));
        assert_eq!(all.holders_of("Ann"), [&key(2), &key(1)], "a Steam account counts first");
        // The other key can be linked as well and keeps its name.
        assert_eq!(all.link(&sign_in(&key(1), None, ANN, None)).unwrap().identity.display_name, "Ann");
    }

    #[test]
    fn the_file_keeps_unknown_fields_and_is_never_overwritten_when_unreadable() {
        let dir = std::env::temp_dir().join(format!("poz2-web-identities-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(IDENTITIES_FILE);
        let store = IdentityStore::new(&dir);
        assert!(store.read().unwrap().players.is_empty());

        let file = serde_json::json!({ "schema": SCHEMA, "server_note": 7, "players": {
            key(1): { "pubkey_hex": key(1), "display_name": "Ann", "last_seen": 5 },
        }});
        std::fs::write(&path, file.to_string()).unwrap();
        store.link(&sign_in(&key(1), None, ANN, None)).unwrap().unwrap();
        let written: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!((&written["server_note"], &written["players"][key(1)]["last_seen"]), (&7.into(), &5.into()));
        assert_eq!(written["players"][key(1)]["steam_id"], ANN);
        assert!(written["players"][key(1)].get("coh2_imported_rank").is_none(), "no nulls in the file");
        assert!(store.read().unwrap().players[&key(1)].verified());

        for bad in ["{ half a fi", r#"{"schema":"poz2.identities.v2","players":{}}"#] {
            std::fs::write(&path, bad).unwrap();
            assert!(store.link(&sign_in(&key(2), None, BO, None)).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), bad);
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no temporary file is left behind");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
