//! How many people play on a server, on which versions, and how many matches they finish.
//!
//! Only numbers are kept for good: `server_metrics.json` in the server's data folder has a row
//! for each of the last [`KEEP_DAYS`] days (UTC) and totals since the first one. There is no
//! address, name, key or anything else about one player in it.
//!
//! To count somebody once a day, and once a week and a month, the server has to notice that it has
//! seen them before. For that alone `server_metrics_seen.json` holds a piece of the SHA-256 of
//! each player's key with a random salt. Every day has a salt of its own, so the entries of two
//! days cannot be compared with each other, and after [`RECENT_DAYS`] days a day's salt and
//! entries are deleted. Players without a key count once for every connection and leave no entry.
//!
//! Whoever holds a connection holds a [`Presence`]; that is how the server knows who is here now.
//! Everything happens in memory. [`ServerMetrics::save_due`] writes it out now and then, on the
//! thread that calls it. A server that is killed loses what came since.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::direct_messages::make_private;
use crate::draft::TeamSize;
use crate::identity::normalize_pubkey;
use crate::ladder::write_atomic_through;

/// The numbers, inside the server's data folder.
pub const SERVER_METRICS_FILE: &str = "server_metrics.json";
pub const SERVER_METRICS_SCHEMA: &str = "poz2.server-metrics.v1";
/// What tells the server that it has counted somebody already.
pub const SERVER_METRICS_SEEN_FILE: &str = "server_metrics_seen.json";
const SEEN_SCHEMA: &str = "poz2.server-metrics-seen.v1";

/// Days with a row of their own.
pub const KEEP_DAYS: i64 = 90;
/// Days somebody is recognised for: the longest stretch players are counted over.
pub const RECENT_DAYS: i64 = 30;
const WEEK: i64 = 7;

/// Kinds of matches in `matches_completed_daily`.
pub(crate) const AUTOMATCH: &str = "automatch";
pub(crate) const AUTOMATCH_VS_AI: &str = "automatch_vs_ai";
pub(crate) const CUSTOM: &str = "custom";

/// Most players counted on one day: strangers can make up keys without end.
const MAX_PLAYERS_PER_DAY: u32 = 20_000;
/// Most versions told apart in one list. Clients announce their own, so there is no end to them.
const MAX_VERSIONS: usize = 64;
const OTHER_VERSIONS: &str = "other";
/// Somebody who is here and has not said what they run.
const UNKNOWN_VERSION: &str = "unknown";

/// News are written out no more often than this.
const SAVE_EVERY: Duration = Duration::from_secs(15);
/// Without news the file is written this often all the same: a reader can tell by its age that the
/// server is gone, and with it everybody who was online.
const HEARTBEAT: Duration = Duration::from_secs(60);

type Counts = BTreeMap<String, u64>;
type Daily<T> = BTreeMap<String, T>;

/// `server_metrics.json`. Days are written `2026-12-29`, and one on which nothing happened has no
/// entry.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Numbers {
    schema: String,
    /// When this was written, in seconds since 1970.
    updated_unix: u64,
    /// Players connected at that time.
    current_online: u64,
    current_online_by_version: Counts,
    active_players: ActivePlayers,
    /// Different players of each day.
    active_players_daily: Daily<u64>,
    /// How many of them had been here in the [`RECENT_DAYS`] days up to then, by the number of days
    /// since the last time. This is what counts a stretch of days without counting anybody twice.
    returning_players_daily: Daily<BTreeMap<i64, u64>>,
    /// Different players of each day by version. Whoever updates counts for both.
    versions_daily: Daily<Counts>,
    /// Most players connected at the same time.
    peak_concurrent_daily: Daily<u64>,
    /// Matches played to a result, by kind and by mode.
    matches_completed_daily: Daily<BTreeMap<String, Counts>>,
    totals: Totals,
}

/// Different players of the last 1, 7 and 30 days up to and with `day`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct ActivePlayers {
    day: String,
    dau: u64,
    wau: u64,
    mau: u64,
}

/// Since the first day.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Totals {
    since: String,
    /// The players of every day added up. Who came on two days counts twice: nobody is recognised
    /// for long enough to say more.
    player_days: u64,
    version_player_days: Counts,
    peak_concurrent: u64,
    peak_concurrent_day: String,
    matches_completed: BTreeMap<String, Counts>,
}

/// `server_metrics_seen.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Seen {
    schema: String,
    days: Daily<SeenDay>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct SeenDay {
    salt: String,
    players: BTreeSet<u64>,
    /// Players with their version. Only needed while the day lasts.
    versions: BTreeSet<u64>,
}

impl SeenDay {
    fn entry(&self, key: &str, version: &str) -> u64 {
        let hash = poz2_vfs::sha256_parts_hex([self.salt.as_bytes(), b"\n", key.as_bytes(), b"\n", version.as_bytes()]);
        hash.get(..16).and_then(|start| u64::from_str_radix(start, 16).ok()).unwrap_or_default()
    }
}

/// Somebody who is connected. Held in memory only.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Who {
    Key(String),
    /// A connection without a key.
    Anonymous(u64),
}

struct Online {
    connections: u32,
    version: Option<String>,
}

#[derive(Default)]
struct Book {
    /// `None` keeps everything in memory.
    dir: Option<PathBuf>,
    numbers: Numbers,
    seen: Seen,
    /// Today, in days since 1970, once anything has happened.
    today: Option<i64>,
    online: BTreeMap<Who, Online>,
    last_anonymous: u64,
    unsaved: bool,
    seen_unsaved: bool,
    saved_at: Option<Instant>,
    /// The latest day with more players than are counted, so that it is logged once.
    full_on: Option<i64>,
    /// The latest trouble with the files, so that it is logged once.
    trouble: Option<String>,
    log: Vec<String>,
}

impl Book {
    /// Begin a new day, if there is one. Whoever is online plays on it as well.
    fn roll(&mut self, now_unix: u64) -> i64 {
        let today = i64::try_from(now_unix / 86_400).unwrap_or_default();
        if self.today == Some(today) {
            return today;
        }
        self.today = Some(today);
        let numbers = &mut self.numbers;
        let oldest = day_name(today - KEEP_DAYS + 1);
        numbers.active_players_daily.retain(|day, _| *day >= oldest);
        numbers.returning_players_daily.retain(|day, _| *day >= oldest);
        numbers.versions_daily.retain(|day, _| *day >= oldest);
        numbers.peak_concurrent_daily.retain(|day, _| *day >= oldest);
        numbers.matches_completed_daily.retain(|day, _| *day >= oldest);
        let name = day_name(today);
        if numbers.totals.since.is_empty() {
            numbers.totals.since.clone_from(&name);
        }
        let oldest = day_name(today - RECENT_DAYS + 1);
        self.seen.days.retain(|day, _| *day >= oldest);
        for (_, day) in self.seen.days.iter_mut().filter(|(day, _)| **day != name) {
            day.versions.clear();
        }
        self.seen.days.entry(name).or_insert_with(|| SeenDay { salt: new_salt(), ..Default::default() });
        self.unsaved = true;
        self.seen_unsaved = true;
        let online: Vec<(Who, Option<String>)> = self.online.iter().map(|(who, o)| (who.clone(), o.version.clone())).collect();
        for (who, version) in online {
            self.count_player(today, &who, true);
            if let Some(version) = version {
                self.count_version(today, &who, &version);
            }
        }
        self.count_peak(today);
        today
    }

    fn arrive(&mut self, who: &Who, version: Option<String>, now_unix: u64) {
        let today = self.roll(now_unix);
        self.unsaved = true;
        let online = self.online.entry(who.clone()).or_insert(Online { connections: 0, version: None });
        online.connections += 1;
        self.count_player(today, who, false);
        self.count_peak(today);
        self.announce(who, version, now_unix);
    }

    /// `who` runs `version`.
    fn announce(&mut self, who: &Who, version: Option<String>, now_unix: u64) {
        let today = self.roll(now_unix);
        let Some((version, online)) = version.zip(self.online.get_mut(who)) else { return };
        let news = online.version.as_ref() != Some(&version);
        online.version = Some(version.clone());
        self.unsaved |= news;
        // Players with a key may be back on a version the day has seen them on.
        if news || matches!(who, Who::Key(_)) {
            self.count_version(today, who, &version);
        }
    }

    fn depart(&mut self, who: &Who) {
        self.unsaved = true;
        if let Some(online) = self.online.get_mut(who) {
            online.connections -= 1;
            if online.connections == 0 {
                self.online.remove(who);
            }
        }
    }

    /// Count `who` for `today`, unless the day has them already. `stayed`: they have been online
    /// since the day before.
    fn count_player(&mut self, today: i64, who: &Who, stayed: bool) {
        let name = day_name(today);
        let active = self.numbers.active_players_daily.get(&name).copied().unwrap_or_default();
        let full = active >= u64::from(MAX_PLAYERS_PER_DAY);
        let last_here = match who {
            Who::Anonymous(_) => stayed.then_some(1),
            Who::Key(key) => {
                let Some(day) = self.seen.days.get_mut(&name) else { return };
                let entry = day.entry(key, "");
                if day.players.contains(&entry) {
                    return;
                }
                if !full {
                    day.players.insert(entry);
                    self.seen_unsaved = true;
                }
                (1..RECENT_DAYS).find(|ago| {
                    let day = self.seen.days.get(&day_name(today - ago));
                    day.is_some_and(|day| day.players.contains(&day.entry(key, "")))
                })
            }
        };
        if full {
            if self.full_on.replace(today) != Some(today) {
                self.log.push(format!("{MAX_PLAYERS_PER_DAY} players counted on {name}; the metrics leave out the rest"));
            }
            return;
        }
        self.unsaved = true;
        self.numbers.totals.player_days += 1;
        *self.numbers.active_players_daily.entry(name.clone()).or_default() += 1;
        if let Some(ago) = last_here {
            *self.numbers.returning_players_daily.entry(name).or_default().entry(ago).or_default() += 1;
        }
    }

    fn count_version(&mut self, today: i64, who: &Who, version: &str) {
        let name = day_name(today);
        if let Who::Key(key) = who {
            let Some(day) = self.seen.days.get_mut(&name) else { return };
            if day.versions.len() >= 2 * MAX_PLAYERS_PER_DAY as usize || !day.versions.insert(day.entry(key, version)) {
                return;
            }
            self.seen_unsaved = true;
        }
        self.unsaved = true;
        add_version(self.numbers.versions_daily.entry(name).or_default(), version);
        add_version(&mut self.numbers.totals.version_player_days, version);
    }

    fn count_peak(&mut self, today: i64) {
        let online = self.online.len() as u64;
        if online == 0 {
            return;
        }
        let name = day_name(today);
        let totals = &mut self.numbers.totals;
        if online > totals.peak_concurrent {
            totals.peak_concurrent = online;
            totals.peak_concurrent_day.clone_from(&name);
        }
        let peak = self.numbers.peak_concurrent_daily.entry(name).or_default();
        *peak = online.max(*peak);
    }

    fn count_match(&mut self, kind: &str, mode: TeamSize, now_unix: u64) {
        let name = day_name(self.roll(now_unix));
        self.unsaved = true;
        let day = self.numbers.matches_completed_daily.entry(name).or_default();
        for kinds in [day, &mut self.numbers.totals.matches_completed] {
            *kinds.entry(kind.into()).or_default().entry(mode.label().into()).or_default() += 1;
        }
    }

    /// How many different players the `days` days up to `today` had.
    fn players_in(&self, today: i64, days: i64) -> u64 {
        let of_day = |ago: i64| {
            let name = day_name(today - ago);
            let all = self.numbers.active_players_daily.get(&name).copied().unwrap_or_default();
            // Who had been here since the stretch began has been counted on that day.
            let again = self.numbers.returning_players_daily.get(&name).into_iter().flatten();
            let again: u64 = again.filter(|(since, _)| **since + ago < days).map(|(_, players)| *players).sum();
            all.saturating_sub(again)
        };
        (0..days).map(of_day).sum()
    }

    /// The file as it should be now.
    fn numbers_at(&mut self, now_unix: u64) -> Numbers {
        let today = self.roll(now_unix);
        let mut by_version = Counts::new();
        for online in self.online.values() {
            add_version(&mut by_version, online.version.as_deref().unwrap_or(UNKNOWN_VERSION));
        }
        Numbers {
            schema: SERVER_METRICS_SCHEMA.into(),
            updated_unix: now_unix,
            current_online: self.online.len() as u64,
            current_online_by_version: by_version,
            active_players: ActivePlayers {
                day: day_name(today),
                dau: self.players_in(today, 1),
                wau: self.players_in(today, WEEK),
                mau: self.players_in(today, RECENT_DAYS),
            },
            ..self.numbers.clone()
        }
    }
}

/// The metrics of one server. Clones are the same metrics.
#[derive(Clone, Default)]
pub struct ServerMetrics {
    book: Arc<Mutex<Book>>,
}

impl std::fmt::Debug for ServerMetrics {
    // It knows the keys of everybody who is online.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerMetrics").finish_non_exhaustive()
    }
}

impl ServerMetrics {
    pub fn in_memory() -> Self {
        Self::default()
    }

    /// The metrics kept in `dir`, and lines for the server's log. Nobody should miss a match for
    /// the sake of its statistics, so a file that cannot be read is put aside and they start over.
    pub fn load_in(dir: &Path) -> (Self, Vec<String>) {
        let mut log = Vec::new();
        let numbers = read_or_put_aside::<Numbers>(&dir.join(SERVER_METRICS_FILE), SERVER_METRICS_SCHEMA, |n| &n.schema, &mut log);
        let seen = read_or_put_aside::<Seen>(&dir.join(SERVER_METRICS_SEEN_FILE), SEEN_SCHEMA, |s| &s.schema, &mut log);
        // A file that could not even be moved must not be written over.
        let dir = (numbers.is_some() && seen.is_some()).then(|| dir.to_path_buf());
        let book = Book { dir, numbers: numbers.unwrap_or_default(), seen: seen.unwrap_or_default(), ..Book::default() };
        (Self { book: Arc::new(Mutex::new(book)) }, log)
    }

    fn lock(&self) -> MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(|err| err.into_inner())
    }

    /// The player on a connection is here, under the key `pubkey_hex` if they have one, and runs
    /// `client_version` unless that is empty. `held` is the presence of that connection: it stays
    /// theirs as long as they are the same player.
    pub(crate) fn welcome(&self, held: &mut Option<Presence>, pubkey_hex: Option<&str>, client_version: &str) {
        let key = pubkey_hex.and_then(normalize_pubkey);
        let version = version_label(client_version);
        let same = held.as_ref().is_some_and(|presence| match &presence.who {
            Who::Key(known) => key.as_ref() == Some(known),
            Who::Anonymous(_) => key.is_none(),
        });
        if let Some(presence) = held.as_ref().filter(|_| same) {
            return self.lock().announce(&presence.who, version, unix_now());
        }
        // First they go, or for a moment there would be one player too many.
        *held = None;
        let mut book = self.lock();
        let who = key.map_or_else(
            || {
                book.last_anonymous += 1;
                Who::Anonymous(book.last_anonymous)
            },
            Who::Key,
        );
        book.arrive(&who, version, unix_now());
        drop(book);
        *held = Some(Presence { metrics: self.clone(), who });
    }

    /// A match was played to its end.
    pub(crate) fn match_completed(&self, kind: &str, mode: TeamSize) {
        self.lock().count_match(kind, mode, unix_now());
    }

    /// The contents of `server_metrics.json` as of now.
    pub fn json(&self) -> serde_json::Value {
        let numbers = self.lock().numbers_at(unix_now());
        serde_json::to_value(numbers).unwrap_or_default()
    }

    /// Write the files if it is time to. Call it a few times a second, from a thread that may wait
    /// for the disk. Returns lines for the server's log.
    #[must_use]
    pub fn save_due(&self) -> Vec<String> {
        let due = {
            let book = self.lock();
            let wait = if book.unsaved { SAVE_EVERY } else { HEARTBEAT };
            book.saved_at.is_none_or(|at| at.elapsed() >= wait)
        };
        if due { self.save() } else { std::mem::take(&mut self.lock().log) }
    }

    /// Write the files now. Returns lines for the server's log.
    #[must_use]
    pub fn save(&self) -> Vec<String> {
        let (dir, numbers, seen) = {
            let mut book = self.lock();
            book.saved_at = Some(Instant::now());
            let Some(dir) = book.dir.clone() else {
                return std::mem::take(&mut book.log);
            };
            let numbers = book.numbers_at(unix_now());
            let seen = book.seen_unsaved.then(|| Seen { schema: SEEN_SCHEMA.into(), ..book.seen.clone() });
            (book.unsaved, book.seen_unsaved) = (false, false);
            (dir, numbers, seen)
        };
        let has_seen = seen.is_some();
        let written = seen
            .map_or(Ok(()), |seen| write_private(&dir.join(SERVER_METRICS_SEEN_FILE), &seen))
            .and_then(|()| write_private(&dir.join(SERVER_METRICS_FILE), &numbers));
        let mut book = self.lock();
        match written {
            Ok(()) => book.trouble = None,
            Err(err) => {
                book.unsaved = true;
                book.seen_unsaved |= has_seen;
                let why = format!("metrics not saved: {err:#}");
                if book.trouble.as_ref() != Some(&why) {
                    book.log.push(why.clone());
                    book.trouble = Some(why);
                }
            }
        }
        std::mem::take(&mut book.log)
    }
}

/// Somebody is connected, for as long as this lives.
#[derive(Debug)]
pub(crate) struct Presence {
    metrics: ServerMetrics,
    who: Who,
}

impl std::fmt::Debug for Who {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if matches!(self, Self::Key(_)) { "Key" } else { "Anonymous" })
    }
}

impl Drop for Presence {
    fn drop(&mut self) {
        self.metrics.lock().depart(&self.who);
    }
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |t| t.as_secs())
}

/// `0.97.0` of an announced build: which commit it was built from would tell the few who build
/// their own from everybody else. `None` when nothing was announced.
fn version_label(wire: &str) -> Option<String> {
    let wire = wire.trim();
    if wire.is_empty() {
        return None;
    }
    let version = poz2_version::parse_version(poz2_version::split_wire(wire).0);
    let real = version.filter(|(major, minor, patch)| (*major).max(*minor).max(*patch) < 10_000);
    Some(real.map_or_else(|| OTHER_VERSIONS.into(), |(major, minor, patch)| format!("{major}.{minor}.{patch}")))
}

/// One player more on `version`.
fn add_version(counts: &mut Counts, version: &str) {
    let room = counts.contains_key(version) || counts.len() < MAX_VERSIONS;
    *counts.entry(if room { version } else { OTHER_VERSIONS }.into()).or_default() += 1;
}

fn new_salt() -> String {
    // The server's own source of numbers nobody can guess; the other one does without the system.
    crate::identity::new_challenge()
        .unwrap_or_else(|_| format!("{:016x}{:016x}", crate::session::entropy(), crate::session::entropy()))
}

/// `2026-12-29` for days since 1970 (Howard Hinnant's days-to-civil algorithm).
fn day_name(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{:02}", doy - (153 * mp + 2) / 5 + 1)
}

/// The file at `path`, or an empty one when there is none. One that is damaged or of another
/// schema is renamed; `None` when that did not work either.
fn read_or_put_aside<T: Default + DeserializeOwned>(
    path: &Path,
    schema: &str,
    schema_of: impl Fn(&T) -> &String,
    log: &mut Vec<String>,
) -> Option<T> {
    let read = match fs::read(path) {
        Err(err) if err.kind() == ErrorKind::NotFound => return Some(T::default()),
        Err(err) => Err(err.to_string()),
        Ok(bytes) => serde_json::from_slice::<T>(&bytes).map_err(|err| err.to_string()),
    };
    let why = match read {
        Ok(file) if schema_of(&file) == schema => return Some(file),
        Ok(file) => format!("it has the schema {:?}, not {schema}", schema_of(&file)),
        Err(why) => why,
    };
    let aside = path.with_extension("json.damaged");
    match fs::rename(path, &aside) {
        Ok(()) => {
            log.push(format!("metrics start over: {} is unusable ({why}) and now {}", path.display(), aside.display()));
            Some(T::default())
        }
        Err(err) => {
            log.push(format!("metrics are not kept: {} is unusable ({why}) and cannot be moved ({err})", path.display()));
            None
        }
    }
}

/// Replace `path`, which only the server's user may read.
fn write_private(path: &Path, content: &impl Serialize) -> anyhow::Result<()> {
    let tmp = path.with_extension("json.tmp");
    make_private(&tmp)?;
    write_atomic_through(path, &tmp, &serde_json::to_vec(content)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-29.
    const DAY: u64 = 20_816;
    const NOON: u64 = 43_200;

    fn at(day: u64) -> u64 {
        day * 86_400 + NOON
    }

    fn key(n: u32) -> Who {
        Who::Key(format!("{n:064x}"))
    }

    fn version(text: &str) -> Option<String> {
        version_label(text)
    }

    /// `who` looks in at `now` and leaves again.
    fn visit(book: &mut Book, who: &Who, on: &str, now: u64) {
        book.arrive(who, version(on), now);
        book.depart(who);
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("poz2-server-metrics-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn days_have_their_names() {
        assert_eq!(day_name(0), "1970-01-01");
        assert_eq!(day_name(11_016), "2000-02-29");
        assert_eq!(day_name(DAY as i64), "2026-12-29");
        assert_eq!(day_name(DAY as i64 + 3), "2027-01-01");
    }

    #[test]
    fn a_version_says_nothing_about_who_built_it() {
        assert_eq!(version("0.97.0+abc1234.t0123456789ab").as_deref(), Some("0.97.0"));
        assert_eq!(version("v0.97.0").as_deref(), Some("0.97.0"));
        assert_eq!(version(" "), None);
        for odd in ["10.0.0.1", "jd's own build", "0.97", "0.97.99999999", "<b>"] {
            assert_eq!(version(odd).as_deref(), Some(OTHER_VERSIONS), "{odd}");
        }
    }

    #[test]
    fn everybody_counts_once_a_day_a_week_and_a_month() {
        let mut book = Book::default();
        // Ann comes every day of 40, Bob on the first and the last, Cat 10 days before the end.
        for day in DAY - 39..=DAY {
            visit(&mut book, &key(1), "0.97.0", at(day));
            visit(&mut book, &key(1), "0.97.0", at(day) + 60);
            if day == DAY - 39 || day == DAY {
                visit(&mut book, &key(2), "0.97.0", at(day));
            }
            if day == DAY - 10 {
                visit(&mut book, &key(3), "0.96.2", at(day));
            }
        }
        let numbers = book.numbers_at(at(DAY));
        let active = &numbers.active_players;
        assert_eq!((active.dau, active.wau, active.mau), (2, 2, 3));
        assert_eq!(numbers.active_players_daily["2026-12-19"], 2);
        assert_eq!(numbers.totals.player_days, 43);
        // Two days on nobody has been here on the day itself.
        let active = book.numbers_at(at(DAY + 2)).active_players;
        assert_eq!((active.day.as_str(), active.dau, active.wau, active.mau), ("2026-12-31", 0, 2, 3));
        let active = book.numbers_at(at(DAY + 29)).active_players;
        assert_eq!((active.dau, active.wau, active.mau), (0, 0, 2));
        let active = book.numbers_at(at(DAY + 30)).active_players;
        assert_eq!((active.dau, active.wau, active.mau), (0, 0, 0));
    }

    /// The short way of counting a stretch of days gives what a list of everybody would.
    #[test]
    fn stretches_agree_with_a_plain_count() {
        let mut book = Book::default();
        let mut days: Vec<BTreeSet<u32>> = Vec::new();
        let mut dice = 7u64;
        for day in 0..60 {
            let mut here = BTreeSet::new();
            for player in 0..40 {
                dice = crate::draft::splitmix64(dice);
                // Some come nearly daily, some hardly ever.
                if dice.is_multiple_of(u64::from(player) + 1) {
                    here.insert(player);
                    visit(&mut book, &key(player), "0.97.0", at(DAY + day));
                }
            }
            days.push(here);
            for stretch in [1, 7, 30] {
                let plain: BTreeSet<&u32> = days.iter().rev().take(stretch).flatten().collect();
                let counted = book.players_in((DAY + day) as i64, stretch as i64);
                assert_eq!(counted, plain.len() as u64, "day {day}, {stretch} days");
            }
        }
    }

    #[test]
    fn versions_and_the_peak_count_people_not_connections() {
        let mut book = Book::default();
        let (ann, bob) = (key(1), key(2));
        book.arrive(&ann, version("0.96.2+aaaaaaa"), at(DAY));
        book.arrive(&ann, None, at(DAY));
        book.arrive(&bob, None, at(DAY));
        let now = book.numbers_at(at(DAY));
        assert_eq!(now.current_online, 2);
        assert_eq!(now.current_online_by_version, Counts::from([("0.96.2".into(), 1), ("unknown".into(), 1)]));
        book.announce(&bob, version("0.97.0"), at(DAY));
        // Ann leaves with one of her connections, then for good, and comes back updated.
        book.depart(&ann);
        assert_eq!(book.numbers_at(at(DAY)).current_online, 2);
        book.depart(&ann);
        visit(&mut book, &ann, "0.97.0", at(DAY));
        visit(&mut book, &ann, "0.97.0", at(DAY));
        let now = book.numbers_at(at(DAY));
        assert_eq!(now.current_online_by_version, Counts::from([("0.97.0".into(), 1)]));
        assert_eq!(now.versions_daily["2026-12-29"], Counts::from([("0.96.2".into(), 1), ("0.97.0".into(), 2)]));
        assert_eq!(now.active_players_daily["2026-12-29"], 2);
        assert_eq!(now.peak_concurrent_daily["2026-12-29"], 2);
        assert_eq!((now.totals.peak_concurrent, now.totals.peak_concurrent_day.as_str()), (2, "2026-12-29"));
    }

    #[test]
    fn whoever_plays_past_midnight_plays_on_both_days() {
        let mut book = Book::default();
        book.arrive(&key(1), version("0.97.0"), at(DAY));
        book.arrive(&Who::Anonymous(1), version("0.97.0"), at(DAY));
        let numbers = book.numbers_at(at(DAY + 1));
        for day in ["2026-12-29", "2026-12-30"] {
            assert_eq!(numbers.active_players_daily[day], 2, "{day}");
            assert_eq!(numbers.versions_daily[day]["0.97.0"], 2, "{day}");
            assert_eq!(numbers.peak_concurrent_daily[day], 2, "{day}");
        }
        assert_eq!((numbers.active_players.dau, numbers.active_players.wau), (2, 2));
    }

    #[test]
    fn old_days_go_and_totals_stay() {
        let mut book = Book::default();
        visit(&mut book, &key(1), "0.96.2", at(DAY));
        book.count_match(AUTOMATCH, TeamSize::OneVOne, at(DAY));
        book.count_match(CUSTOM, TeamSize::FourVFour, at(DAY + 1));
        book.count_match(CUSTOM, TeamSize::FourVFour, at(DAY + 1));
        book.roll(at(DAY + 29));
        assert!(book.seen.days.contains_key("2026-12-29"));
        book.roll(at(DAY + 30));
        assert!(!book.seen.days.contains_key("2026-12-29"), "nobody is recognised for longer than it takes");
        assert_eq!(book.numbers_at(at(DAY + 89)).active_players_daily.len(), 1);
        let numbers = book.numbers_at(at(DAY + 90));
        assert!(numbers.active_players_daily.is_empty() && numbers.versions_daily.is_empty());
        assert!(numbers.peak_concurrent_daily.is_empty() && numbers.returning_players_daily.is_empty());
        assert_eq!(numbers.matches_completed_daily.len(), 1);
        assert_eq!(numbers.matches_completed_daily["2026-12-30"][CUSTOM]["4v4"], 2);
        let totals = numbers.totals;
        assert_eq!((totals.since.as_str(), totals.player_days, totals.peak_concurrent), ("2026-12-29", 1, 1));
        assert_eq!((totals.matches_completed[AUTOMATCH]["1v1"], totals.matches_completed[CUSTOM]["4v4"]), (1, 2));
        assert_eq!(totals.version_player_days["0.96.2"], 1);
    }

    #[test]
    fn made_up_versions_and_keys_do_not_fill_the_server() {
        let mut book = Book::default();
        for n in 0..200 {
            visit(&mut book, &key(n), &format!("0.{n}.0"), at(DAY));
        }
        let versions = &book.numbers.versions_daily["2026-12-29"];
        assert_eq!(versions.len(), MAX_VERSIONS + 1);
        assert_eq!(versions.values().sum::<u64>(), 200, "nobody is left out");
        book.numbers.active_players_daily.insert("2026-12-29".into(), MAX_PLAYERS_PER_DAY.into());
        for n in 200..210 {
            visit(&mut book, &key(n), "0.97.0", at(DAY));
        }
        assert_eq!(book.numbers.active_players_daily["2026-12-29"], u64::from(MAX_PLAYERS_PER_DAY));
        assert_eq!(book.seen.days["2026-12-29"].players.len(), 200);
        assert_eq!(book.log.len(), 1, "{:?}", book.log);
    }

    #[test]
    fn a_connection_that_proves_a_key_is_still_one_player() {
        let metrics = ServerMetrics::in_memory();
        let ann = crate::PlayerIdentity::generate().unwrap().pubkey_hex();
        let (mut desk, mut room) = (None, None);
        metrics.welcome(&mut desk, None, "0.97.0");
        metrics.welcome(&mut desk, None, "0.97.0");
        assert_eq!(metrics.json()["current_online"], 1);
        metrics.welcome(&mut desk, Some(&ann), "");
        metrics.welcome(&mut room, Some(&ann.to_uppercase()), "0.97.0");
        let json = metrics.json();
        assert_eq!((&json["current_online"], &json["current_online_by_version"]["0.97.0"]), (&1.into(), &1.into()));
        assert_eq!(json["peak_concurrent_daily"].as_object().unwrap().values().next().unwrap(), 1);
        drop(desk);
        assert_eq!(metrics.json()["current_online"], 1);
        drop(room);
        assert_eq!(metrics.json()["current_online"], 0);
    }

    #[test]
    fn a_restart_counts_nobody_twice_and_the_files_name_nobody() {
        let dir = temp_dir("restart");
        let ann = crate::PlayerIdentity::generate().unwrap().pubkey_hex();
        let before = {
            let (metrics, log) = ServerMetrics::load_in(&dir);
            assert!(log.is_empty(), "{log:?}");
            let mut here = None;
            metrics.welcome(&mut here, Some(&ann), "0.97.0+abc1234");
            metrics.match_completed(CUSTOM, TeamSize::TwoVTwo);
            assert!(metrics.save_due().is_empty());
            assert_eq!(metrics.json()["current_online"], 1);
            metrics.json()
        };
        for file in [SERVER_METRICS_FILE, SERVER_METRICS_SEEN_FILE] {
            let text = fs::read_to_string(dir.join(file)).unwrap();
            assert!(!text.contains(&ann) && !text.contains(&ann[..16]), "{file} names a player: {text}");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = fs::metadata(dir.join(file)).unwrap().permissions().mode();
                assert_eq!(mode & 0o777, 0o600, "{file}");
            }
        }
        let numbers = fs::read_to_string(dir.join(SERVER_METRICS_FILE)).unwrap();
        assert!(!numbers.contains("salt"), "{numbers}");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2, "no temporary file is left");

        let (metrics, log) = ServerMetrics::load_in(&dir);
        assert!(log.is_empty(), "{log:?}");
        assert_eq!(metrics.json()["current_online"], 0, "the old server's players are not here");
        let mut here = None;
        metrics.welcome(&mut here, Some(&ann), "0.97.0+abc1234");
        let after = metrics.json();
        for same in ["active_players_daily", "versions_daily", "matches_completed_daily", "totals"] {
            assert_eq!(after[same], before[same], "{same}");
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_damaged_file_is_put_aside() {
        let dir = temp_dir("damaged");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(SERVER_METRICS_FILE), "{\"schema\":").unwrap();
        fs::write(dir.join(SERVER_METRICS_SEEN_FILE), "{\"schema\":\"poz2.server-metrics-seen.v9\"}").unwrap();
        let (metrics, log) = ServerMetrics::load_in(&dir);
        assert_eq!(log.len(), 2, "{log:?}");
        assert_eq!(fs::read_to_string(dir.join("server_metrics.json.damaged")).unwrap(), "{\"schema\":");
        assert!(metrics.save().is_empty());
        assert!(ServerMetrics::load_in(&dir).1.is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn trouble_with_the_disk_is_logged_once_and_loses_nothing() {
        let dir = temp_dir("trouble");
        let (metrics, _) = ServerMetrics::load_in(&dir);
        // A file where the folder should be.
        fs::write(&dir, "").unwrap();
        metrics.match_completed(AUTOMATCH, TeamSize::OneVOne);
        assert_eq!(metrics.save().len(), 1);
        assert!(metrics.save().is_empty());
        fs::remove_file(&dir).unwrap();
        assert!(metrics.save().is_empty());
        let (metrics, _) = ServerMetrics::load_in(&dir);
        assert_eq!(metrics.json()["totals"]["matches_completed"]["automatch"]["1v1"], 1);
        assert!(dir.join(SERVER_METRICS_SEEN_FILE).exists());
        let _ = fs::remove_dir_all(dir);
    }
}
