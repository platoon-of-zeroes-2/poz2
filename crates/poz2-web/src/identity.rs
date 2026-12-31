//! Which Steam account owns which player key, kept in `<ladder-dir>/identities.json`.
//!
//! A player is an Ed25519 public key made by the game client. Linking it to a Steam account
//! shows the player as verified, and lets the owner move to a new key when the old one is lost:
//! signing in with the same Steam account revokes the old key. `poz2-server` reads and writes
//! the same file, so fields this side does not know are kept as they are.
//!
//! A display name belongs to nobody alone. Any number of keys may have the same one, linked or
//! not, and `Name#1234` ([`poz2_version::format_tag`]) tells them apart.
//!
//! Public keys are not secret, so a key that already belongs to one Steam account is never
//! handed to another: anyone could otherwise relink a stranger's key.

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
    /// The owner has moved to another key.
    #[serde(default, deserialize_with = "or_default")]
    pub revoked: bool,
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
    /// `None` when Relic did not answer or knows no such player.
    pub standings: Option<&'a Standings>,
    /// The latest CoH2 matches; empty when there are none or Relic did not answer.
    pub recent_matches: &'a [Coh2Match],
    pub now_epoch_secs: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Linked {
    pub identity: Identity,
    /// An older key of the same Steam account was revoked.
    pub recovered: bool,
    /// Another key in use has the same name, so people need the tag to tell the two apart.
    pub name_shared: bool,
}

/// The key already belongs to another Steam account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyTaken;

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

    /// The key that took over from `pubkey_hex`, or itself while it is in use.
    pub fn current_key<'a>(&'a self, pubkey_hex: &'a str) -> &'a str {
        let Some(steam) = self.players.get(pubkey_hex).filter(|p| p.revoked).and_then(Identity::steam) else {
            return pubkey_hex;
        };
        self.players.iter().find(|(_, p)| !p.revoked && p.steam() == Some(steam)).map_or(pubkey_hex, |(key, _)| key)
    }

    /// Give the key to the Steam account, taking over from that account's older key if any.
    pub fn link(&mut self, by: &SignIn) -> Result<Linked, KeyTaken> {
        let own = self.players.get(by.pubkey_hex).cloned().unwrap_or_default();
        if own.steam().is_some_and(|id| id != by.steam_id) {
            return Err(KeyTaken);
        }
        let id = player_id(by.pubkey_hex).unwrap_or_default();
        let old = self
            .players
            .iter()
            .filter(|(key, p)| *key != by.pubkey_hex && !p.revoked && p.steam() == Some(by.steam_id))
            .max_by_key(|(_, p)| p.linked_at_epoch_secs)
            .map(|(_, p)| p.clone());
        let recovered = old.is_some();
        let base = old.as_ref().unwrap_or(&own);

        // A recovery keeps the name the player chose, which their ratings go by; otherwise
        // they may choose again. Whoever never chose one goes by their Steam name.
        let held = clean_name(&base.display_name).filter(|n| chosen_name(n, &base.player_id) && chosen_name(n, &id));
        let asked = by.name.and_then(clean_name).filter(|n| chosen_name(n, &id));
        let persona = by.standings.and_then(|s| clean_name(s.alias.as_deref()?));
        let steam_name = persona.or_else(|| base.steam_name.clone());
        // Somebody may be called "Commander" on Steam; the name is still nobody's here.
        let steam = steam_name.as_deref().and_then(clean_name).filter(|n| chosen_name(n, &id));
        let wishes = match (recovered, by.use_steam_name) {
            (true, true) => [held, steam, asked],
            (true, false) => [held, asked, steam],
            (false, true) => [steam, asked, held],
            (false, false) => [asked, held, steam],
        };
        let display_name = wishes.into_iter().flatten().next().unwrap_or_else(|| fallback_name(&id));

        // The imported standing is a starting point, so the first import stays.
        let rank = base.coh2_imported_rank.or_else(|| by.standings?.rank);
        // The record is there to look at, so the newest counts; what cannot be had now stays.
        let boards = by.standings.map_or(&base.coh2_boards, |s| &s.boards).clone();
        let matches = if by.recent_matches.is_empty() { &base.coh2_recent_matches } else { by.recent_matches }.to_vec();
        let identity = Identity {
            pubkey_hex: by.pubkey_hex.to_string(),
            player_id: id,
            display_name,
            steam_id: Some(by.steam_id.to_string()),
            steam_name,
            coh2_imported_rank: rank,
            coh2_imported_elo: base.coh2_imported_elo.or_else(|| rank.map(elo_of_rank)),
            // Steam's country counts first, then the one `poz2-server` knows from the address.
            country_code: by
                .standings
                .and_then(|s| country(s.country.as_deref()?))
                .or_else(|| base.country_code.clone())
                .or_else(|| own.country_code.clone()),
            coh2_boards: boards,
            coh2_recent_matches: matches,
            linked_at_epoch_secs: by.now_epoch_secs,
            revoked: false,
            extra: own.extra,
        };
        for (key, p) in &mut self.players {
            if key != by.pubkey_hex && p.steam() == Some(by.steam_id) {
                p.revoked = true;
                // They have moved to the new key; a second copy only makes the file longer.
                p.coh2_boards.clear();
                p.coh2_recent_matches.clear();
            }
        }
        self.players.insert(by.pubkey_hex.to_string(), identity.clone());
        let name_shared = self.holders_of(&identity.display_name).iter().any(|key| *key != by.pubkey_hex);
        Ok(Linked { identity, recovered, name_shared })
    }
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
    pub fn link(&self, by: &SignIn) -> io::Result<Result<Linked, KeyTaken>> {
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
        let linked = match all.link(by) {
            Ok(linked) => linked,
            Err(taken) => return Ok(Err(taken)),
        };
        write_atomic(&self.path, &serde_json::to_vec_pretty(&all).map_err(io::Error::other)?)?;
        Ok(Ok(linked))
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
        SignIn { pubkey_hex, name, use_steam_name: false, steam_id, standings, recent_matches: &[], now_epoch_secs: 1_798_300_000 }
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

        // A lost key while Relic is down altogether.
        let moved = all.link(&sign_in(&b, None, ANN, None)).unwrap();
        assert!(moved.recovered);
        assert_eq!((&moved.identity.coh2_boards, moved.identity.coh2_recent_matches.as_slice()), (&second.boards, &history[..]));
        assert!(all.players[&a].revoked && all.players[&a].coh2_boards.is_empty() && all.players[&a].coh2_recent_matches.is_empty());
        // And back to the old key.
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
    fn a_new_key_of_the_same_account_takes_over() {
        let mut all = Identities::default();
        let ranked = standings("AnnOnSteam", 14);
        let first = all.link(&sign_in(&key(1), Some("Ann"), ANN, Some(&ranked))).unwrap();
        assert!(!first.recovered);
        assert_eq!((first.identity.coh2_imported_rank, first.identity.coh2_imported_elo), (Some(14), Some(1540.0)));

        // Relic does not answer this time, and the new client sends a default name.
        let (b, c) = (key(2), key(3));
        let second = all.link(&sign_in(&b, Some("Player"), ANN, None)).unwrap();
        assert!(second.recovered);
        let now = &all.players[&b];
        assert_eq!((now.display_name.as_str(), now.steam_name.as_deref()), ("Ann", Some("AnnOnSteam")));
        assert_eq!((now.coh2_imported_rank, now.coh2_imported_elo, now.country()), (Some(14), Some(1540.0), Some("US".into())));
        assert!(all.players[&key(1)].revoked && !all.players[&key(1)].verified() && now.verified());

        // The replaced key cannot be claimed by someone else, but its owner may return to it.
        assert_eq!(all.link(&sign_in(&key(1), None, BO, None)), Err(KeyTaken));
        assert!(all.link(&sign_in(&key(1), None, ANN, None)).unwrap().recovered);
        assert!(all.link(&sign_in(&c, None, ANN, None)).unwrap().recovered);
        let active: Vec<&str> = all.players.values().filter(|p| !p.revoked).map(|p| p.pubkey_hex.as_str()).collect();
        assert_eq!(active, [c.as_str()], "one key per account");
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
        // A lost key whose account had no country: the new key's address says more than nothing.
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
        assert_eq!(name_of(&key(2), Some("Anna"), true, Some(&persona)), "Ann", "a recovery keeps the name");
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
        assert_eq!(all.link(&sign_in(&key(1), Some("Bo"), BO, None)), Err(KeyTaken));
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
        // A replaced key counts for nobody, not even for its owner's new one.
        let ann = all.link(&sign_in(&key(3), None, ANN, None)).unwrap();
        assert_eq!((ann.identity.display_name.as_str(), ann.name_shared), ("Anna", false));
        assert_eq!((all.current_key(&key(1)), all.current_key(&key(2))), (key(3).as_str(), key(2).as_str()));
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
