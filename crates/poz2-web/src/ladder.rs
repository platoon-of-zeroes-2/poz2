//! The automatch leaderboards and match history, read only.
//!
//! `poz2-server` keeps both in its data folder (`ladder.json`, `match_history.json`) and
//! replaces them atomically after every match, so this side just reads them. What goes out is
//! put together field by field from [`Row`] and [`Match`]: player names as the players typed
//! them, armies, ratings and results, and from `identities.json` whether a name is verified,
//! its country, its CoH2 rank and its imported CoH2 record. Nothing else in the files can reach
//! the page.
//!
//! A **position** is a place on a board, 1 for the highest Elo. A **rank** is a level from 1 to 20
//! that depends on the Elo alone. The pages call them `#1` and `Lv 15`.
//!
//! How many players wait in the automatch queues is not in these files: the game asks the
//! matchmaker itself (`queue_pulse` of its server info).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::identity::{Identities, Identity, IdentityStore, elo_of_rank, name_key};
use crate::steam::{Coh2Board, Coh2Match};

/// Most rows one request returns.
pub const MAX_ROWS: usize = 100;
/// Most matches one request returns.
pub const MAX_MATCHES: usize = 50;
/// Longest player name, in characters (as `poz2-server` cuts them).
pub const MAX_NAME: usize = 32;

/// Where `poz2-server` starts a player it knows nothing about, and the bounds it keeps an
/// imported start within.
const START_ELO: f64 = 1000.0;
const SEED_ELO_MIN: f64 = 700.0;
const SEED_ELO_MAX: f64 = 1850.0;

/// An automatch queue. The files hold the variant's name, the site says `1v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum Mode {
    #[serde(rename(serialize = "1v1"))]
    OneVOne,
    #[serde(rename(serialize = "2v2"))]
    TwoVTwo,
    #[serde(rename(serialize = "3v3"))]
    ThreeVThree,
    #[serde(rename(serialize = "4v4"))]
    FourVFour,
}

impl Mode {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "1v1" => Some(Self::OneVOne),
            "2v2" => Some(Self::TwoVTwo),
            "3v3" => Some(Self::ThreeVThree),
            "4v4" => Some(Self::FourVFour),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::OneVOne => "1v1",
            Self::TwoVTwo => "2v2",
            Self::ThreeVThree => "3v3",
            Self::FourVFour => "4v4",
        }
    }
}

/// The army of a [`Row::coh2_seed`] whose CoH2 record names none.
pub const ANY_ARMY: &str = "Any";

/// The armies' ladder codes and names.
const ARMIES: [(&str, &str); 5] = [
    ("soviet", "Soviet"),
    ("german", "Wehrmacht"),
    ("aef", "USF"),
    ("west_german", "OKW"),
    ("british", "British"),
];

/// The army's ladder code, if `text` is one.
pub fn army(text: &str) -> Option<&'static str> {
    ARMIES.iter().find(|(code, _)| *code == text).map(|(code, _)| *code)
}

fn army_name(code: &str) -> &'static str {
    ARMIES.iter().find(|(c, _)| *c == code).map_or("Unknown", |(_, name)| name)
}

/// Rank 1 to 20 as the game shows it (`poz2_net::rank_from_elo`).
fn rank_of(elo: f64) -> u8 {
    if !elo.is_finite() || elo <= 760.0 {
        return 1;
    }
    (1.0 + ((elo - 760.0) / 60.0).floor()).min(20.0) as u8
}

#[derive(Debug, Default, Deserialize)]
struct LadderFile {
    #[serde(default)]
    entries: BTreeMap<String, Entry>,
}

#[derive(Debug, Deserialize)]
struct Entry {
    name: String,
    faction: String,
    mode: Mode,
    elo: f64,
    wins: u32,
    losses: u32,
    #[serde(default)]
    streak: i32,
}

#[derive(Debug, Deserialize)]
struct HistoryFile {
    #[serde(default)]
    matches: Vec<Played>,
}

#[derive(Debug, Deserialize)]
struct Played {
    mode: Mode,
    map: String,
    duration_secs: u32,
    winning_team: u8,
    ended_unix: u64,
    players: Vec<PlayedBy>,
}

#[derive(Debug, Deserialize)]
struct PlayedBy {
    name: String,
    faction: String,
    team: u8,
    old_elo: f64,
    new_elo: f64,
    #[serde(default)]
    party: bool,
}

/// One line of a leaderboard.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Row {
    /// 1-based place on the board asked for: the whole queue's, or that of one army in it.
    pub position: usize,
    pub name: String,
    pub faction: String,
    pub army: &'static str,
    pub mode: Mode,
    pub elo: i64,
    /// The level 1 to 20 for this Elo, not a place.
    pub rank: u8,
    pub wins: u32,
    pub losses: u32,
    /// Wins in a row, or losses when negative.
    pub streak: i32,
    /// The name belongs to a player with a linked Steam account.
    pub verified: bool,
    /// Two letters, when the player's key is known with one.
    pub country_code: Option<String>,
    /// The player's Elo over every army and queue, each weighted by its games.
    pub global_elo: f64,
    /// Rank 1 to 20 on CoH2's own ladder, verified players only.
    pub coh2_imported_rank: Option<u8>,
    /// No automatch in this queue here yet: `elo` and `rank` are what the player's CoH2
    /// standings start them at, `army` the one they play best there ([`ANY_ARMY`] when CoH2
    /// knows none in this queue).
    pub coh2_seed: bool,
}

/// The highest place a player holds on the board of one queue and army.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BestPosition {
    pub position: usize,
    pub mode: Mode,
    pub faction: String,
    pub army: &'static str,
}

impl BestPosition {
    /// Of a player's [`Ladder::player`] rows. Of equal places, the one with the higher Elo.
    pub fn of(ratings: &[Row]) -> Option<Self> {
        let best = ratings.iter().min_by_key(|row| (row.position, std::cmp::Reverse(row.elo)))?;
        Some(Self { position: best.position, mode: best.mode, faction: best.faction.clone(), army: best.army })
    }
}

/// A player with a linked Steam account, whether or not they have a rating here.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LinkedPlayer {
    pub name: String,
    /// Always true: the others have no Steam account.
    pub verified: bool,
    pub country_code: Option<String>,
    pub coh2_imported_rank: Option<u8>,
    /// The Elo those standings start the player at here.
    pub coh2_imported_elo: Option<f64>,
}

impl LinkedPlayer {
    fn new(identity: &Identity) -> Self {
        Self {
            name: shown(&identity.display_name),
            verified: identity.verified(),
            country_code: identity.country(),
            coh2_imported_rank: identity.coh2_imported_rank,
            coh2_imported_elo: identity.coh2_imported_elo,
        }
    }
}

/// Whether a linked player brought any CoH2 standings along.
fn has_standings(identity: &Identity) -> bool {
    identity.coh2_imported_rank.is_some() || identity.coh2_imported_elo.is_some() || !identity.coh2_boards.is_empty()
}

/// The Elo a player without a rating here starts with, as `poz2-server` works it out.
fn seed_elo(identity: &Identity) -> f64 {
    let elo = identity.coh2_imported_elo.or_else(|| identity.coh2_imported_rank.map(elo_of_rank));
    elo.filter(|elo| elo.is_finite()).unwrap_or(START_ELO).clamp(SEED_ELO_MIN, SEED_ELO_MAX)
}

/// The army a player did best with in CoH2's `mode` queue; only `army`, if given.
fn best_army(identity: &Identity, mode: Mode, army: Option<&str>) -> Option<(&'static str, &'static str)> {
    let boards = identity.coh2_boards.iter().filter(|b| b.mode == mode.label()).filter_map(|b| {
        let code = ARMIES.iter().find(|(_, name)| *name == b.army)?;
        army.is_none_or(|a| a == code.0).then_some((b, *code))
    });
    boards.max_by_key(|(b, _)| (b.rank, b.best_rank, b.wins)).map(|(_, code)| code)
}

/// What a linked player brought along from CoH2.
#[derive(Debug, Clone, PartialEq)]
pub struct Career {
    pub player: LinkedPlayer,
    pub boards: Vec<Coh2Board>,
    pub recent_matches: Vec<Coh2Match>,
}

impl Career {
    fn of(identity: &Identity) -> Self {
        Self {
            player: LinkedPlayer::new(identity),
            boards: identity.coh2_boards.clone(),
            recent_matches: identity.coh2_recent_matches.clone(),
        }
    }
}

/// One finished match.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Match {
    pub mode: Mode,
    pub map: String,
    pub duration_secs: u32,
    pub winning_team: u8,
    /// RFC 3339, UTC.
    pub ended_at: String,
    pub players: Vec<MatchPlayer>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MatchPlayer {
    pub name: String,
    pub faction: String,
    pub army: &'static str,
    pub team: u8,
    pub elo: i64,
    pub elo_change: i64,
    /// Queued in a party.
    pub party: bool,
}

/// A name fit to show: printable and not too long.
fn shown(name: &str) -> String {
    name.trim().chars().filter(|c| !c.is_control()).take(MAX_NAME).collect()
}

fn whole(elo: f64) -> i64 {
    elo.round() as i64
}

/// A file read again only when it has changed.
pub(crate) struct Cached<T> {
    path: PathBuf,
    #[allow(clippy::type_complexity)]
    seen: Mutex<Option<((SystemTime, u64), Arc<T>)>>,
}

impl<T: DeserializeOwned> Cached<T> {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self { path, seen: Mutex::new(None) }
    }

    /// `None` when there is no such file (nobody has played yet).
    pub(crate) fn read(&self) -> io::Result<Option<Arc<T>>> {
        let meta = match std::fs::metadata(&self.path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let stamp = (meta.modified()?, meta.len());
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((was, value)) = &*seen
            && *was == stamp
        {
            return Ok(Some(value.clone()));
        }
        let value: T = serde_json::from_slice(&std::fs::read(&self.path)?).map_err(io::Error::other)?;
        let value = Arc::new(value);
        *seen = Some((stamp, value.clone()));
        Ok(Some(value))
    }
}

/// The ladder of the `poz2-server` whose data folder this is.
pub struct Ladder {
    dir: PathBuf,
    ratings: Cached<LadderFile>,
    history: Cached<HistoryFile>,
    identities: IdentityStore,
}

impl Ladder {
    pub fn new(server_data_dir: &Path) -> Self {
        Self {
            dir: server_data_dir.to_path_buf(),
            ratings: Cached::new(server_data_dir.join("ladder.json")),
            history: Cached::new(server_data_dir.join("match_history.json")),
            identities: IdentityStore::new(server_data_dir),
        }
    }

    /// The data folder of the `poz2-server`.
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn identities(&self) -> &IdentityStore {
        &self.identities
    }

    /// Who is known. The boards do without when the file cannot be read.
    fn known(&self) -> Arc<Identities> {
        self.identities.read().unwrap_or_else(|e| {
            eprintln!("poz2-web: identities not shown: {e}");
            Arc::default()
        })
    }

    /// The board of `mode` (and one army), best first: whoever has played this queue here, then
    /// the linked players their CoH2 standings give a starting Elo ([`Row::coh2_seed`]). With
    /// `search`, only the players whose name contains it, each with their place on the whole
    /// board.
    pub fn board(&self, mode: Mode, army: Option<&str>, search: &str, limit: usize) -> io::Result<Vec<Row>> {
        let file = self.ratings.read()?.unwrap_or_default();
        let needle = search.trim().to_lowercase();
        let known = self.known();
        let people = People::new(&file, &known);
        let mut rows = places(&file, &people, mode, army);
        rows.extend(seeds(&file, &people, &known, mode, army, rows.len()));
        let rows = rows.into_iter();
        Ok(rows.filter(|row| row.name.to_lowercase().contains(&needle)).take(limit.min(MAX_ROWS)).collect())
    }

    /// Every rating of the player called `name`, best first, each with its place among the
    /// players of the same army and queue.
    pub fn player(&self, name: &str) -> io::Result<Vec<Row>> {
        let Some(file) = self.ratings.read()? else {
            return Ok(Vec::new());
        };
        let lower = name.trim().to_lowercase();
        let known = self.known();
        let people = People::new(&file, &known);
        let mut rows = Vec::new();
        for entry in file.entries.values().filter(|e| shown(&e.name).to_lowercase() == lower) {
            let board = places(&file, &people, entry.mode, Some(&entry.faction));
            rows.extend(board.into_iter().filter(|row| row.name.to_lowercase() == lower));
        }
        rows.sort_by_key(|row| std::cmp::Reverse(row.elo));
        Ok(rows)
    }

    /// The CoH2 record of the linked player called `name`.
    pub fn career(&self, name: &str) -> Option<Career> {
        let key = name_key(name);
        let known = self.known();
        known.players.values().find(|p| !key.is_empty() && name_key(&p.display_name) == key && p.verified()).map(Career::of)
    }

    /// The display name behind a player key, and the CoH2 record when it is linked. `None` for
    /// a key nobody uses, or no longer.
    pub fn by_key(&self, pubkey_hex: &str) -> Option<(String, Option<Career>)> {
        let known = self.known();
        let identity = known.players.get(pubkey_hex).filter(|p| !p.revoked)?;
        Some((shown(&identity.display_name), identity.verified().then(|| Career::of(identity))))
    }

    /// The linked players no board shows yet, because they have neither finished an automatch
    /// here nor any CoH2 standings, by name. With `search`, only those whose name contains it.
    pub fn newcomers(&self, search: &str, limit: usize) -> io::Result<Vec<LinkedPlayer>> {
        let file = self.ratings.read()?;
        let entries = file.iter().flat_map(|f| f.entries.values());
        let rated: HashSet<String> = entries.filter(|e| e.wins + e.losses > 0).map(|e| name_key(&e.name)).collect();
        let needle = search.trim().to_lowercase();
        let known = self.known();
        let linked = known.players.values().filter(|p| p.verified() && !has_standings(p));
        let mut new: Vec<LinkedPlayer> = linked
            .filter(|p| !rated.contains(&name_key(&p.display_name)))
            .map(LinkedPlayer::new)
            .filter(|p| !p.name.is_empty() && p.name.to_lowercase().contains(&needle))
            .collect();
        new.sort_by_cached_key(|p| p.name.to_lowercase());
        new.truncate(limit.min(MAX_ROWS));
        Ok(new)
    }

    /// The latest matches, newest first: everyone's, or one player's.
    pub fn matches(&self, name: Option<&str>, mode: Option<Mode>, limit: usize) -> io::Result<Vec<Match>> {
        let Some(file) = self.history.read()? else {
            return Ok(Vec::new());
        };
        let lower = name.map(|n| n.trim().to_lowercase());
        let played = file.matches.iter().rev();
        Ok(played
            .filter(|m| mode.is_none_or(|mode| m.mode == mode))
            .filter(|m| {
                lower.as_ref().is_none_or(|name| m.players.iter().any(|p| shown(&p.name).to_lowercase() == *name))
            })
            .take(limit.min(MAX_MATCHES))
            .map(|m| Match {
                mode: m.mode,
                map: shown_map(&m.map),
                duration_secs: m.duration_secs,
                winning_team: m.winning_team,
                ended_at: crate::time::rfc3339(i64::try_from(m.ended_unix).unwrap_or(0)),
                players: m
                    .players
                    .iter()
                    .map(|p| MatchPlayer {
                        name: shown(&p.name),
                        faction: p.faction.clone(),
                        army: army_name(&p.faction),
                        team: p.team,
                        elo: whole(p.new_elo),
                        elo_change: whole(p.new_elo - p.old_elo),
                        party: p.party,
                    })
                    .collect(),
            })
            .collect())
    }
}

/// `"4p_rails_and_metal"` as `"Rails And Metal"`.
pub(crate) fn shown_map(stem: &str) -> String {
    let bare = match stem.split_once('_') {
        Some((size, rest)) if size.ends_with('p') && size[..size.len() - 1].bytes().all(|b| b.is_ascii_digit()) => rest,
        _ => stem,
    };
    let words = bare.split('_').filter(|w| !w.is_empty()).map(|word| {
        let mut chars = word.chars().filter(|c| !c.is_control());
        chars.next().map(|first| first.to_uppercase().chain(chars).collect::<String>()).unwrap_or_default()
    });
    words.collect::<Vec<_>>().join(" ").chars().take(64).collect()
}

/// What the boards say about a player beyond one rating, by [`name_key`].
struct People<'a> {
    global: HashMap<String, f64>,
    identity: HashMap<String, &'a Identity>,
}

impl<'a> People<'a> {
    fn new(file: &LadderFile, known: &'a Identities) -> Self {
        let mut sums: HashMap<String, (f64, f64)> = HashMap::new();
        for e in file.entries.values() {
            let games = f64::from(e.wins) + f64::from(e.losses);
            let (elo, all) = sums.entry(name_key(&e.name)).or_default();
            *elo += e.elo * games;
            *all += games;
        }
        // Tenths are plenty.
        let mean = |(elo, games): (f64, f64)| (elo / games * 10.0).round() / 10.0;
        // The server also keeps keys without a Steam account. Should two hold one name, the
        // one with an account counts, so it goes in last.
        let mut active: Vec<&Identity> = known.players.values().filter(|p| !p.revoked).collect();
        active.sort_by_key(|p| p.verified());
        Self {
            global: sums.into_iter().filter(|(_, (_, games))| *games > 0.0).map(|(name, sum)| (name, mean(sum))).collect(),
            identity: active.into_iter().map(|p| (name_key(&p.display_name), p)).filter(|(name, _)| !name.is_empty()).collect(),
        }
    }
}

/// Who has played `mode` here, in the order of `poz2_net::LadderStore`: the higher Elo, then more
/// wins, then the name, then the army.
fn places(file: &LadderFile, people: &People, mode: Mode, army: Option<&str>) -> Vec<Row> {
    let mut entries: Vec<&Entry> = file
        .entries
        .values()
        .filter(|e| e.mode == mode && e.wins + e.losses > 0 && army.is_none_or(|a| e.faction == a))
        .collect();
    entries.sort_by(|a, b| {
        b.elo
            .total_cmp(&a.elo)
            .then(b.wins.cmp(&a.wins))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.faction.cmp(&b.faction))
    });
    let rows = entries.into_iter().enumerate().map(|(i, e)| {
        let key = name_key(&e.name);
        let identity = people.identity.get(&key);
        let verified = identity.filter(|p| p.verified());
        Row {
            position: i + 1,
            name: shown(&e.name),
            faction: e.faction.clone(),
            army: army_name(&e.faction),
            mode: e.mode,
            elo: whole(e.elo),
            rank: rank_of(e.elo),
            wins: e.wins,
            losses: e.losses,
            streak: e.streak,
            verified: verified.is_some(),
            country_code: identity.and_then(|p| p.country()),
            global_elo: people.global.get(&key).copied().unwrap_or(e.elo),
            coh2_imported_rank: verified.and_then(|p| p.coh2_imported_rank),
            coh2_seed: false,
        }
    });
    rows.collect()
}

/// The linked players with CoH2 standings who have not played `mode` here, highest starting Elo
/// first, placed after the `rated` rows of the board. With `army`, those with a CoH2 record of
/// it in this queue.
fn seeds(file: &LadderFile, people: &People, known: &Identities, mode: Mode, army: Option<&str>, rated: usize) -> Vec<Row> {
    let played: HashSet<String> =
        file.entries.values().filter(|e| e.mode == mode && e.wins + e.losses > 0).map(|e| name_key(&e.name)).collect();
    let mut rows: Vec<Row> = known
        .players
        .values()
        .filter(|p| p.verified() && has_standings(p) && !played.contains(&name_key(&p.display_name)))
        .filter_map(|p| {
            let best = best_army(p, mode, army);
            if army.is_some() && best.is_none() {
                return None;
            }
            let (faction, army) = best.unwrap_or(("", ANY_ARMY));
            // Whoever has played other queues here starts from that.
            let global = people.global.get(&name_key(&p.display_name)).copied();
            let elo = global.map_or_else(|| seed_elo(p), |elo| elo.clamp(SEED_ELO_MIN, SEED_ELO_MAX));
            Some(Row {
                position: 0,
                name: shown(&p.display_name),
                faction: faction.into(),
                army,
                mode,
                elo: whole(elo),
                rank: rank_of(elo),
                wins: 0,
                losses: 0,
                streak: 0,
                verified: true,
                country_code: p.country(),
                global_elo: global.unwrap_or(elo),
                coh2_imported_rank: p.coh2_imported_rank,
                coh2_seed: true,
            })
        })
        .filter(|row| !row.name.is_empty())
        .collect();
    rows.sort_by_cached_key(|row| (std::cmp::Reverse((row.elo, row.coh2_imported_rank)), row.name.to_lowercase()));
    for (i, row) in rows.iter_mut().enumerate() {
        row.position = rated + i + 1;
    }
    rows
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

    use axum::Router;
    use axum::body::Body;
    use axum::http::{HeaderMap, Request, StatusCode, header};
    use http_body_util::BodyExt;
    use serde_json::Value;
    use tower::ServiceExt;

    use super::*;
    use crate::{AppConfig, Limits, Store, site};

    static SEQ: AtomicU32 = AtomicU32::new(0);

    fn temp_root() -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("poz2-web-ladder-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn app(root: &Path, cfg: AppConfig) -> Router {
        site(Store::open(root.join("bugs")).unwrap(), cfg, None, Some(Ladder::new(root)))
    }

    async fn get(app: &Router, uri: &str) -> (StatusCode, HeaderMap, String) {
        let request = Request::get(uri).header("x-real-ip", "203.0.113.7").body(Body::empty()).unwrap();
        let res = app.clone().oneshot(request).await.unwrap();
        let (status, headers) = (res.status(), res.headers().clone());
        let body = res.into_body().collect().await.unwrap().to_bytes().to_vec();
        (status, headers, String::from_utf8(body).unwrap())
    }

    async fn json(app: &Router, uri: &str) -> Value {
        let (status, headers, body) = get(app, uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        assert_eq!(headers[header::CONTENT_TYPE], "application/json");
        serde_json::from_str(&body).unwrap()
    }

    /// Files as `poz2-server` writes them, with a few fields it does not write.
    fn write_files(root: &Path) {
        let entry = |name: &str, faction: &str, mode: &str, elo: f64, wins: u32| {
            serde_json::json!({
                "name": name, "faction": faction, "mode": mode, "elo": elo, "wins": wins, "losses": 1,
                "streak": 2, "peak_elo": elo, "email": "secret@example.invalid", "ip": "198.51.100.77",
            })
        };
        let ladder = serde_json::json!({ "schema": "poz2.ladder.v1", "entries": {
            "ann|soviet|1v1": entry("Ann", "soviet", "OneVOne", 1100.4, 5),
            "bo|german|1v1": entry("Bo", "german", "OneVOne", 1900.0, 9),
            "joanna|soviet|1v1": entry("Joanna", "soviet", "OneVOne", 1050.0, 2),
            "ann|aef|2v2": entry("Ann", "aef", "TwoVTwo", 990.0, 1),
            "x|soviet|1v1": entry("<img src=x>\u{7}", "soviet", "OneVOne", 700.0, 1),
        }});
        std::fs::write(root.join("ladder.json"), ladder.to_string()).unwrap();
        let player = |name: &str, faction: &str, team: u8, change: f64| {
            serde_json::json!({
                "name": name, "faction": faction, "team": team, "old_elo": 1000.0, "new_elo": 1000.0 + change,
                "party": false, "conn": 4711, "ip": "198.51.100.77",
            })
        };
        let game = |at: u64, mode: &str, players: Vec<Value>| {
            serde_json::json!({
                "id": "00ab", "mode": mode, "map": "4p_rails_and_metal", "duration_secs": 1500,
                "winning_team": 0, "ended_unix": at, "players": players, "token": "do-not-tell",
            })
        };
        let history = serde_json::json!({ "schema": "poz2.match_history.v1", "matches": [
            game(951_782_400, "OneVOne", vec![player("Ann", "soviet", 0, 12.0), player("Bo", "german", 1, -12.0)]),
            game(1_797_249_845, "TwoVTwo", vec![player("Bo", "german", 1, -11.6)]),
        ]});
        std::fs::write(root.join("match_history.json"), history.to_string()).unwrap();
    }

    #[tokio::test]
    async fn the_board_ranks_filters_and_searches() {
        let root = temp_root();
        write_files(&root);
        let app = app(&root, AppConfig::default());
        let names = |v: &Value| -> Vec<String> {
            v["rows"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap().to_string()).collect()
        };
        let all = json(&app, "/api/ladder?mode=1v1").await;
        assert_eq!(names(&all), ["Bo", "Ann", "Joanna", "<img src=x>"]);
        let bo = &all["rows"][0];
        assert_eq!((bo["position"].as_u64(), bo["rank"].as_u64(), bo["elo"].as_i64()), (Some(1), Some(20), Some(1900)));
        assert_eq!((bo["army"].as_str(), bo["mode"].as_str()), (Some("Wehrmacht"), Some("1v1")));
        assert_eq!(names(&json(&app, "/api/ladder?mode=1v1&faction=soviet").await)[0], "Ann");
        assert_eq!(names(&json(&app, "/api/ladder?mode=1v1&limit=1").await), ["Bo"]);
        let found = json(&app, "/api/ladder?mode=1v1&search=ANN").await;
        assert_eq!(names(&found), ["Ann", "Joanna"]);
        assert_eq!(found["rows"][1]["position"], 3, "the place on the whole board");
        assert!(names(&json(&app, "/api/ladder?mode=4v4").await).is_empty());
        for bad in ["/api/ladder?mode=5v5", "/api/ladder?mode=1v1&faction=martian", "/api/matches?mode=x"] {
            assert_eq!(get(&app, bad).await.0, StatusCode::BAD_REQUEST, "{bad}");
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn linked_players_follow_the_rated_ones_by_their_coh2_standings() {
        let root = temp_root();
        write_files(&root);
        let board = |mode: &str, army: &str, rank: u8, wins: u32| {
            serde_json::json!({
                "mode": mode, "army": army, "rank": rank, "best_rank": rank, "leaderboard_rank": 5,
                "wins": wins, "losses": 1, "streak": 1, "drops": 0, "disputes": 0,
            })
        };
        let person = |n: u8, name: &str, rank: Option<u8>, boards: Vec<Value>, revoked: bool| {
            let key = format!("{n:02x}").repeat(32);
            let value = serde_json::json!({
                "pubkey_hex": key, "player_id": "x", "display_name": name, "steam_id": format!("{n}"),
                "coh2_imported_rank": rank, "coh2_imported_elo": rank.map(elo_of_rank), "coh2_boards": boards, "revoked": revoked,
            });
            (key, value)
        };
        let players: serde_json::Map<String, Value> = [
            person(1, "Cy", Some(12), vec![board("1v1", "Soviet", 12, 9), board("1v1", "OKW", 9, 90), board("2v2", "USF", 3, 1)], false),
            person(2, "Di", Some(19), vec![board("2v2", "British", 19, 40)], false),
            person(3, "Ann", Some(20), vec![board("1v1", "Soviet", 20, 40)], false),
            person(4, "Gone", Some(20), vec![board("1v1", "Soviet", 20, 40)], true),
            person(5, "Plain", None, vec![], false),
        ]
        .into_iter()
        .collect();
        let file = serde_json::json!({ "schema": "poz2.identities.v1", "players": players });
        std::fs::write(root.join("identities.json"), file.to_string()).unwrap();
        let app = app(&root, AppConfig::default());
        let rows = async |query: &str| -> Vec<(u64, String, String, bool)> {
            let board = json(&app, &format!("/api/ladder?{query}")).await;
            let row = |r: &Value| {
                let text = |k: &str| r[k].as_str().unwrap().to_string();
                (r["position"].as_u64().unwrap(), text("name"), text("army"), r["coh2_seed"].as_bool().unwrap())
            };
            board["rows"].as_array().unwrap().iter().map(row).collect()
        };
        let row = |at: u64, name: &str, army: &str, seed: bool| (at, name.to_string(), army.to_string(), seed);

        let all = rows("mode=1v1").await;
        assert_eq!(all.len(), 6, "{all:?}");
        assert_eq!(all[1], row(2, "Ann", "Soviet", false), "rated here: no second row");
        assert_eq!(all[4..], [row(5, "Di", ANY_ARMY, true), row(6, "Cy", "Soviet", true)], "highest starting Elo first");
        assert_eq!(rows("mode=1v1&search=cy").await, [row(6, "Cy", "Soviet", true)]);
        assert_eq!(rows("mode=1v1&faction=west_german").await, [row(1, "Cy", "OKW", true)], "only who has a CoH2 record of it");
        let new = json(&app, "/api/ladder?mode=1v1").await["newcomers"].clone();
        assert_eq!((new.as_array().unwrap().len(), &new[0]["name"]), (1, &Value::from("Plain")));
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn a_player_has_ratings_and_matches() {
        let root = temp_root();
        write_files(&root);
        let app = app(&root, AppConfig::default());
        let ann = json(&app, "/api/ladder/player?name=ann").await;
        let rows = ann["ratings"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0]["mode"].as_str(), rows[0]["position"].as_u64()), (Some("1v1"), Some(1)), "best Soviet");
        assert_eq!(
            ann["best_position"],
            serde_json::json!({ "position": 1, "mode": "1v1", "faction": "soviet", "army": "Soviet" }),
            "first on both boards: the one with more Elo"
        );
        let joanna = json(&app, "/api/ladder/player?name=Joanna").await;
        assert_eq!((&joanna["ratings"][0]["position"], &joanna["best_position"]["position"]), (&2.into(), &2.into()));
        let matches = ann["matches"].as_array().unwrap();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0]["map"], "Rails And Metal");
        assert_eq!(matches[0]["ended_at"], "2000-02-29T00:00:00Z");
        assert_eq!(matches[0]["players"][0]["elo_change"], 12);
        assert_eq!(get(&app, "/api/ladder/player?name=").await.0, StatusCode::BAD_REQUEST);
        let nobody = json(&app, "/api/ladder/player?name=nobody").await;
        assert!(nobody["ratings"].as_array().unwrap().is_empty() && nobody["best_position"].is_null());

        let recent = json(&app, "/api/matches").await;
        let modes: Vec<&str> = recent["matches"].as_array().unwrap().iter().map(|m| m["mode"].as_str().unwrap()).collect();
        assert_eq!(modes, ["2v2", "1v1"], "newest first");
        assert_eq!(json(&app, "/api/matches?mode=1v1").await["matches"].as_array().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn equal_elo_is_placed_by_wins_then_name() {
        let root = temp_root();
        let entry = |name: &str, wins: u32| {
            serde_json::json!({ "name": name, "faction": "soviet", "mode": "OneVOne", "elo": 1200.0, "wins": wins, "losses": 0 })
        };
        let ladder = serde_json::json!({ "entries": { "1": entry("cid", 3), "2": entry("Bo", 3), "3": entry("Dee", 9) } });
        std::fs::write(root.join("ladder.json"), ladder.to_string()).unwrap();
        let app = app(&root, AppConfig::default());
        let board = json(&app, "/api/ladder?mode=1v1").await;
        for (i, name) in ["Dee", "Bo", "cid"].into_iter().enumerate() {
            let row = &board["rows"][i];
            assert_eq!((&row["name"], &row["position"]), (&name.into(), &(i + 1).into()));
            let alone = json(&app, &format!("/api/ladder/player?name={name}")).await;
            assert_eq!(alone["ratings"][0]["position"], i + 1, "{name}");
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn only_public_fields_leave_and_only_by_reading() {
        let root = temp_root();
        write_files(&root);
        let app = app(&root, AppConfig::default());
        for uri in ["/api/ladder?mode=1v1", "/api/ladder/player?name=Ann", "/api/matches"] {
            let (_, _, body) = get(&app, uri).await;
            for secret in ["secret@", "198.51.100", "do-not-tell", "4711", "ip", "\\u0007"] {
                assert!(!body.contains(secret), "{uri} has {secret}: {body}");
            }
            let post = Request::post(uri).body(Body::empty()).unwrap();
            assert_eq!(app.clone().oneshot(post).await.unwrap().status(), StatusCode::METHOD_NOT_ALLOWED);
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn new_results_show_and_missing_or_broken_files_do_not_break_the_site() {
        let root = temp_root();
        let app = app(&root, AppConfig::default());
        assert!(json(&app, "/api/ladder?mode=1v1").await["rows"].as_array().unwrap().is_empty(), "nobody played yet");
        assert!(json(&app, "/api/matches").await["matches"].as_array().unwrap().is_empty());
        write_files(&root);
        assert_eq!(json(&app, "/api/ladder?mode=1v1").await["rows"].as_array().unwrap().len(), 4);
        std::fs::write(root.join("ladder.json"), "{ half a fi").unwrap();
        let (status, _, body) = get(&app, "/api/ladder?mode=1v1").await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert!(!body.contains("line") && !body.contains("ladder.json"), "{body}");
        assert_eq!(get(&app, "/healthz").await.0, StatusCode::OK);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn reading_is_limited_per_address() {
        let root = temp_root();
        let limits = Limits { per_ip: 3, per_ip_window: Duration::from_secs(60), ..Limits::reading() };
        let app = app(&root, AppConfig { reading: limits, ..AppConfig::default() });
        for uri in ["/api/ladder?mode=1v1", "/api/matches", "/api/ladder/player?name=a"] {
            assert_eq!(get(&app, uri).await.0, StatusCode::OK);
        }
        let (status, headers, _) = get(&app, "/api/matches").await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        assert!(headers.contains_key(header::RETRY_AFTER));
        let other = Request::get("/api/matches").header("x-real-ip", "203.0.113.8").body(Body::empty()).unwrap();
        assert_eq!(app.clone().oneshot(other).await.unwrap().status(), StatusCode::OK);
        assert_eq!(get(&app, "/api/issues").await.0, StatusCode::OK, "the bug desk is not behind these limits");
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn the_page_is_there_with_a_ladder_and_not_without() {
        let root = temp_root();
        let with = app(&root, AppConfig::default());
        let (status, headers, page) = get(&with, "/ladder").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CONTENT_TYPE], "text/html; charset=utf-8");
        let csp = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
        assert!(csp.contains("script-src 'self'") && !csp.contains("unsafe"));
        assert!(page.contains("/ladder.js") && page.contains("/app.css"));
        assert!(!page.contains("<script>") && !page.contains("style=") && !page.contains("onclick"), "the policy forbids it");
        let (_, _, script) = get(&with, "/ladder.js").await;
        assert!(!script.contains("innerHTML"));
        // The place comes first, and is not called a rank.
        assert!(page.contains(r#"<thead><tr><th scope="col" title="Place on this board, by Elo">Position</th>"#));
        assert!(script.contains("place(row.position)") && script.contains("data.best_position"));
        let without = crate::router(Store::open(root.join("bugs")).unwrap(), AppConfig::default());
        for uri in ["/ladder", "/api/ladder?mode=1v1", "/api/ladder/player?name=a", "/api/matches"] {
            assert_eq!(get(&without, uri).await.0, StatusCode::NOT_FOUND, "{uri}");
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn ranks_and_map_names_read_like_the_games() {
        for (elo, rank) in [(0.0, 1), (760.0, 1), (820.0, 2), (1000.0, 5), (1900.0, 20), (3000.0, 20), (f64::NAN, 1)] {
            assert_eq!(rank_of(elo), rank, "{elo}");
        }
        assert_eq!(shown_map("8p_la_gleize"), "La Gleize");
        assert_eq!(shown_map("semois"), "Semois");
        assert_eq!(shown_map(""), "");
    }
}
