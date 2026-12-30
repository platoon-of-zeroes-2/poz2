//! How often the game is downloaded, and how often its updater looks for news.
//!
//! Only numbers: a count for each of the last [`KEEP_DAYS`] days (UTC) and totals since the first
//! one, in `web_metrics.json` in the data folder. No address and no browser is written down
//! anywhere. Of a `User-Agent` only the game's own is looked at, and of that only the version and
//! the system; the rest of the world is one number.
//!
//! The downloads GitHub counted for its releases stand beside them, asked for once an hour
//! ([`watch`]). GitHub sits behind [`ReleaseSource`], so tests stay offline.
//!
//! Requests only change numbers in memory. [`keep_saved`] writes them out now and then.

use std::collections::BTreeMap;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::store::write_atomic_private;
use crate::time::rfc3339;
use crate::update::Platform;

/// The numbers, inside the data folder.
pub const WEB_METRICS_FILE: &str = "web_metrics.json";
pub const WEB_METRICS_SCHEMA: &str = "poz2.web-metrics.v1";
/// Days with a row of their own.
pub const KEEP_DAYS: i64 = 90;

/// How often GitHub is asked. Its counts are for reading now and then, and the issues need most of
/// what it allows in an hour.
const GITHUB_EVERY: Duration = Duration::from_secs(60 * 60);
/// Releases kept from GitHub: also those it no longer has among its latest.
const MAX_RELEASES: usize = 200;
const SAVE_EVERY: Duration = Duration::from_secs(10);
/// Far more than 90 days and 200 releases come to.
pub(crate) const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;

/// Most versions told apart on one day: anybody can send the game's `User-Agent` with a new one.
const MAX_VERSIONS: usize = 64;
const OTHER_VERSIONS: &str = "other";
const UNKNOWN: &str = "unknown";
/// How the game's updater begins its `User-Agent`.
const CLIENT_AGENT: &str = "poz2-client/";

pub(crate) type Counts = BTreeMap<String, u64>;
/// Version, then platform.
pub(crate) type ByVersion = BTreeMap<String, Counts>;
/// The day as `2026-12-29`.
pub(crate) type Daily<T> = BTreeMap<String, T>;

/// `web_metrics.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WebNumbers {
    pub(crate) schema: String,
    pub(crate) updated_at: String,
    /// Builds sent to the last byte, by release version and platform.
    pub(crate) downloads_daily: Daily<ByVersion>,
    /// Requests for the public `manifest.json`.
    pub(crate) update_checks_daily: Daily<Checks>,
    pub(crate) totals: Totals,
    pub(crate) github: GithubDownloads,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Checks {
    pub all: u64,
    /// Those the game made, by its version and system.
    pub clients: ByVersion,
}

/// Since the first day.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Totals {
    pub since: String,
    pub downloads: ByVersion,
    pub update_checks: u64,
}

/// GitHub's own counts, as they last stood.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct GithubDownloads {
    pub updated_at: Option<String>,
    /// By version, without the tag's `v`.
    pub releases: BTreeMap<String, GithubRelease>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct GithubRelease {
    pub published_at: String,
    pub downloads: Counts,
}

/// Where GitHub's counts come from. Called on a thread that may block.
pub trait ReleaseSource: Send + Sync {
    /// GitHub's list of the latest releases, as JSON.
    fn releases(&self) -> Result<Vec<u8>, String>;
}

#[derive(Deserialize)]
struct RawRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<RawAsset>,
}

#[derive(Deserialize)]
struct RawAsset {
    name: String,
    #[serde(default)]
    download_count: u64,
}

/// The system a release file brings the game to. `None` for everything else a release has: the
/// dedicated server, the command line tools, signatures, checksums and the manifest.
fn client_platform(asset: &str) -> Option<Platform> {
    let name = asset.to_ascii_lowercase();
    let extra = [".sig", ".json", ".txt", ".sha256"].iter().any(|end| name.ends_with(end));
    if extra || name.contains("server") || name.contains("-cli-") {
        None
    } else if name.contains("windows") {
        Some(Platform::Windows)
    } else if name.contains("linux") {
        Some(Platform::Linux)
    } else {
        None
    }
}

struct Book {
    /// `None` keeps everything in memory.
    path: Option<PathBuf>,
    numbers: WebNumbers,
    unsaved: bool,
}

/// The metrics of the site.
pub struct WebMetrics {
    book: Mutex<Book>,
}

impl WebMetrics {
    /// The metrics kept in `data_dir`. The site is worth more than its statistics: a file that
    /// cannot be read is put aside and they start over.
    pub fn open(data_dir: &Path) -> Self {
        let path = data_dir.join(WEB_METRICS_FILE);
        let (path, numbers) = match read_numbers(data_dir) {
            Ok(numbers) => (Some(path), numbers),
            Err(why) => {
                let aside = path.with_extension("json.damaged");
                match std::fs::rename(&path, &aside) {
                    Ok(()) => {
                        eprintln!("poz2-web: metrics start over: {WEB_METRICS_FILE} is unusable ({why}) and now {}", aside.display());
                        (Some(path), WebNumbers::default())
                    }
                    Err(e) => {
                        eprintln!("poz2-web: metrics are not kept: {WEB_METRICS_FILE} is unusable ({why}) and cannot be moved ({e})");
                        (None, WebNumbers::default())
                    }
                }
            }
        };
        WebMetrics { book: Mutex::new(Book { path, numbers, unsaved: false }) }
    }

    fn lock(&self) -> MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn numbers(&self) -> WebNumbers {
        self.lock().numbers.clone()
    }

    /// Somebody has got the build of release `version` for `platform`, all of it.
    pub fn downloaded(&self, version: Option<&str>, platform: Platform) {
        self.count_download(version, platform, unix_now());
    }

    fn count_download(&self, version: Option<&str>, platform: Platform, now: i64) {
        let mut book = self.lock();
        let day = book.today(now);
        let numbers = &mut book.numbers;
        for versions in [numbers.downloads_daily.entry(day).or_default(), &mut numbers.totals.downloads] {
            // The name is the manifest's, so there are only as many as there were releases.
            *versions.entry(version.unwrap_or(UNKNOWN).into()).or_default().entry(platform.as_str().into()).or_default() += 1;
        }
    }

    /// Somebody has asked which release is the latest.
    pub fn checked_for_update(&self, user_agent: Option<&str>) {
        self.count_check(user_agent, unix_now());
    }

    fn count_check(&self, user_agent: Option<&str>, now: i64) {
        let mut book = self.lock();
        let day = book.today(now);
        book.numbers.totals.update_checks += 1;
        let checks = book.numbers.update_checks_daily.entry(day).or_default();
        checks.all += 1;
        if let Some((version, system)) = user_agent.and_then(client_of) {
            let room = checks.clients.contains_key(&version) || checks.clients.len() < MAX_VERSIONS;
            let version = if room { version } else { OTHER_VERSIONS.into() };
            *checks.clients.entry(version).or_default().entry(system.into()).or_default() += 1;
        }
    }

    /// Ask GitHub for its counts. When that fails the last ones stay.
    pub fn refresh_github(&self, source: &dyn ReleaseSource) -> Result<(), String> {
        let releases: Vec<RawRelease> =
            serde_json::from_slice(&source.releases()?).map_err(|e| format!("unexpected answer ({e})"))?;
        let mut book = self.lock();
        let github = &mut book.numbers.github;
        for raw in releases.into_iter().filter(|r| !r.draft) {
            let version = raw.tag_name.strip_prefix('v').unwrap_or(&raw.tag_name);
            let version: String = version.chars().filter(char::is_ascii_graphic).take(32).collect();
            let mut downloads = Counts::new();
            for asset in &raw.assets {
                if let Some(platform) = client_platform(&asset.name) {
                    *downloads.entry(platform.as_str().into()).or_default() += asset.download_count;
                }
            }
            let published_at = raw.published_at.unwrap_or_default().chars().filter(char::is_ascii_graphic).take(32).collect();
            github.releases.insert(version, GithubRelease { published_at, downloads });
        }
        while github.releases.len() > MAX_RELEASES {
            let oldest = github.releases.iter().min_by(|a, b| a.1.published_at.cmp(&b.1.published_at));
            let Some(oldest) = oldest.map(|(version, _)| version.clone()) else { break };
            github.releases.remove(&oldest);
        }
        github.updated_at = Some(rfc3339(unix_now()));
        book.unsaved = true;
        Ok(())
    }

    /// Write the file if anything has changed since the last time.
    pub fn save(&self) -> std::io::Result<()> {
        let (path, numbers) = {
            let mut book = self.lock();
            let Some(path) = book.path.clone().filter(|_| book.unsaved) else { return Ok(()) };
            book.unsaved = false;
            let (schema, updated_at) = (WEB_METRICS_SCHEMA.into(), rfc3339(unix_now()));
            (path, WebNumbers { schema, updated_at, ..book.numbers.clone() })
        };
        let written = serde_json::to_vec(&numbers).map_err(std::io::Error::other).and_then(|bytes| write_atomic_private(&path, &bytes));
        if written.is_err() {
            self.lock().unsaved = true;
        }
        written
    }
}

impl Book {
    /// The name of the day, once the days that are too old for it are gone. Something is about to
    /// be counted.
    fn today(&mut self, now: i64) -> String {
        self.unsaved = true;
        let day = day_name(now);
        let numbers = &mut self.numbers;
        if numbers.totals.since.is_empty() {
            numbers.totals.since.clone_from(&day);
        }
        let oldest = day_name(now - (KEEP_DAYS - 1) * 86_400);
        numbers.downloads_daily.retain(|day, _| *day >= oldest);
        numbers.update_checks_daily.retain(|day, _| *day >= oldest);
        day
    }
}

/// `web_metrics.json` in `data_dir`; without one nothing has been counted.
pub fn read_numbers(data_dir: &Path) -> Result<WebNumbers, String> {
    let Some(bytes) = read_file(&data_dir.join(WEB_METRICS_FILE))? else {
        return Ok(WebNumbers::default());
    };
    let numbers: WebNumbers = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if numbers.schema == WEB_METRICS_SCHEMA {
        Ok(numbers)
    } else {
        Err(format!("it has the schema {:?}, not {WEB_METRICS_SCHEMA}", numbers.schema))
    }
}

/// The whole file, unless there is none.
pub(crate) fn read_file(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let file = match std::fs::File::open(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        other => other.map_err(|e| e.to_string())?,
    };
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_FILE_BYTES { Err("the file is too large".into()) } else { Ok(Some(bytes)) }
}

/// The version and the system in the updater's `User-Agent`, such as
/// `poz2-client/0.97.0+abc1234 (windows)`. Clients up to v0.96 leave the system out.
fn client_of(user_agent: &str) -> Option<(String, &'static str)> {
    let rest = user_agent.strip_prefix(CLIENT_AGENT)?;
    let (wire, about) = rest.split_once(' ').unwrap_or((rest, ""));
    let version = poz2_version::parse_version(poz2_version::split_wire(wire).0);
    let version = version.filter(|(major, minor, patch)| (*major).max(*minor).max(*patch) < 10_000);
    let version = version.map_or_else(|| OTHER_VERSIONS.into(), |(major, minor, patch)| format!("{major}.{minor}.{patch}"));
    let about = about.to_ascii_lowercase();
    let system = [Platform::Windows, Platform::Linux].map(Platform::as_str).into_iter().find(|name| about.contains(name));
    Some((version, system.unwrap_or(UNKNOWN)))
}

/// `2026-12-29`.
pub(crate) fn day_name(unix: i64) -> String {
    let mut day = rfc3339(unix);
    day.truncate(10);
    day
}

/// Seconds since 1970.
pub fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Write `metrics` out every few seconds, from a thread of its own, for as long as the program
/// runs.
pub fn keep_saved(metrics: Arc<WebMetrics>) -> std::io::Result<()> {
    let save = move || {
        let mut failing = false;
        loop {
            std::thread::sleep(SAVE_EVERY);
            let saved = metrics.save();
            if let (Err(e), false) = (&saved, failing) {
                eprintln!("poz2-web: metrics not saved: {e}");
            }
            failing = saved.is_err();
        }
    };
    std::thread::Builder::new().name("metrics".into()).spawn(save).map(drop)
}

/// Ask GitHub for its counts every hour, from a thread of its own, for as long as the program runs.
pub fn watch(metrics: Arc<WebMetrics>, source: Arc<dyn ReleaseSource>) -> std::io::Result<()> {
    let look = move || {
        let mut failing = false;
        loop {
            let outcome = metrics.refresh_github(&*source);
            if let (Err(why), false) = (&outcome, failing) {
                eprintln!("poz2-web: keeping the last known GitHub download counts: {why}");
            }
            failing = outcome.is_err();
            std::thread::sleep(GITHUB_EVERY);
        }
    };
    std::thread::Builder::new().name("github-downloads".into()).spawn(look).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Noon on 2026-12-29.
    const NOON: i64 = 20_816 * 86_400 + 43_200;
    const DAY: i64 = 86_400;

    struct Fake(Result<&'static str, &'static str>);

    impl ReleaseSource for Fake {
        fn releases(&self) -> Result<Vec<u8>, String> {
            self.0.map(|s| s.as_bytes().to_vec()).map_err(str::to_string)
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("poz2-web-metrics-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn only_the_games_own_agent_is_looked_at() {
        let of = |agent: &str| client_of(agent).map(|(version, system)| format!("{version} {system}"));
        assert_eq!(of("poz2-client/0.97.0+abc1234.t0123456789ab (Windows)").as_deref(), Some("0.97.0 windows"));
        assert_eq!(of("poz2-client/0.97.0 (linux; x86_64)").as_deref(), Some("0.97.0 linux"));
        assert_eq!(of("poz2-client/0.96.2+abc1234").as_deref(), Some("0.96.2 unknown"));
        assert_eq!(of("poz2-client/198.51.100.7 me@example.org").as_deref(), Some("other unknown"));
        for other in ["Mozilla/5.0 (X11; Linux x86_64)", "curl/8 poz2-client/0.97.0", ""] {
            assert_eq!(of(other), None, "{other}");
        }
    }

    #[test]
    fn release_files_count_when_they_bring_the_game() {
        for (name, platform) in [
            ("poz2-client-0.96.2-59a74fc-linux", Some("linux")),
            ("poz2-client-0.96.2-59a74fc-windows.exe", Some("windows")),
            ("PlatoonOfZeroes2-Linux-x64-v0.96.2.tar.gz", Some("linux")),
            ("PlatoonOfZeroes2-Windows-x64-v0.96.2.zip", Some("windows")),
            ("poz2-0.96.2-windows-x86_64.zip", Some("windows")),
            ("poz2-client-0.96.2-59a74fc-linux.sig", None),
            ("PlatoonOfZeroes2-Server-Linux-x64-v0.96.2.tar.gz", None),
            ("poz2-server-0.96.2-59a74fc-windows.exe", None),
            ("poz2-cli-0.96.2-59a74fc-windows.exe", None),
            ("manifest.json", None),
            ("SHA256SUMS", None),
        ] {
            assert_eq!(client_platform(name).map(Platform::as_str), platform, "{name}");
        }
    }

    #[test]
    fn days_go_after_ninety_and_totals_stay() {
        let dir = temp_dir("days");
        let metrics = WebMetrics::open(&dir);
        metrics.count_download(Some("0.96.2"), Platform::Linux, NOON);
        metrics.count_download(Some("0.96.2"), Platform::Windows, NOON);
        metrics.count_check(Some("poz2-client/0.96.2"), NOON);
        metrics.count_check(Some("Mozilla/5.0"), NOON);
        metrics.count_download(Some("0.97.0"), Platform::Windows, NOON + 89 * DAY);
        let numbers = metrics.numbers();
        assert_eq!(numbers.downloads_daily["2026-12-29"]["0.96.2"], Counts::from([("linux".into(), 1), ("windows".into(), 1)]));
        assert_eq!(numbers.update_checks_daily["2026-12-29"].all, 2);
        assert_eq!(numbers.update_checks_daily["2026-12-29"].clients["0.96.2"]["unknown"], 1);
        metrics.count_download(None, Platform::Windows, NOON + 90 * DAY);
        let numbers = metrics.numbers();
        assert_eq!(numbers.downloads_daily.keys().collect::<Vec<_>>(), ["2027-03-28", "2027-03-29"]);
        assert!(numbers.update_checks_daily.is_empty());
        assert_eq!((numbers.totals.since.as_str(), numbers.totals.update_checks), ("2026-12-29", 2));
        assert_eq!(numbers.totals.downloads["0.96.2"]["linux"], 1);
        assert_eq!(numbers.totals.downloads["unknown"]["windows"], 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn made_up_versions_do_not_fill_the_file() {
        let dir = temp_dir("flood");
        let metrics = WebMetrics::open(&dir);
        for n in 0..300 {
            metrics.count_check(Some(&format!("poz2-client/0.{n}.0 (linux)")), NOON);
        }
        let checks = &metrics.numbers().update_checks_daily["2026-12-29"];
        assert_eq!((checks.all, checks.clients.len()), (300, MAX_VERSIONS + 1));
        assert_eq!(checks.clients["other"]["linux"], 300 - MAX_VERSIONS as u64);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn github_counts_are_kept_through_an_outage_and_a_restart() {
        let dir = temp_dir("github");
        let metrics = WebMetrics::open(&dir);
        let first = r#"[
            {"tag_name":"v0.98.0","draft":true,"published_at":null,"assets":[{"name":"poz2-client-0.98.0-a-linux","download_count":9}]},
            {"tag_name":"v0.96.2","published_at":"2026-12-30T00:26:30Z","author":{"login":"somebody"},"assets":[
                {"name":"poz2-client-0.96.2-a-linux","download_count":3},
                {"name":"PlatoonOfZeroes2-Linux-x64-v0.96.2.tar.gz","download_count":2},
                {"name":"poz2-client-0.96.2-a-windows.exe","download_count":7},
                {"name":"poz2-server-0.96.2-a-linux","download_count":50}]},
            {"tag_name":"v0.96.1","published_at":"2026-12-29T03:54:29Z","assets":[{"name":"poz2-client-0.96.1-a-linux","download_count":1}]}]"#;
        metrics.refresh_github(&Fake(Ok(first))).unwrap();
        let github = metrics.numbers().github;
        assert_eq!(github.releases.keys().collect::<Vec<_>>(), ["0.96.1", "0.96.2"], "a draft is no release");
        assert_eq!(github.releases["0.96.2"].downloads, Counts::from([("linux".into(), 5), ("windows".into(), 7)]));
        for bad in [Err("offline"), Ok("{\"message\":\"API rate limit exceeded\"}"), Ok("<html>")] {
            assert!(metrics.refresh_github(&Fake(bad)).is_err());
            assert_eq!(metrics.numbers().github, github);
        }
        // An older release has left GitHub's list; its downloads happened all the same.
        let next = r#"[{"tag_name":"v0.96.2","published_at":"2026-12-30T00:26:30Z","assets":[{"name":"poz2-client-0.96.2-a-linux","download_count":4}]}]"#;
        metrics.refresh_github(&Fake(Ok(next))).unwrap();
        metrics.save().unwrap();
        let text = std::fs::read_to_string(dir.join(WEB_METRICS_FILE)).unwrap();
        assert!(!text.contains("somebody"), "{text}");
        let releases = WebMetrics::open(&dir).numbers().github.releases;
        assert_eq!((releases["0.96.1"].downloads["linux"], releases["0.96.2"].downloads["linux"]), (1, 4));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_file_is_private_and_a_damaged_one_is_put_aside() {
        let dir = temp_dir("file");
        let metrics = WebMetrics::open(&dir);
        metrics.save().unwrap();
        let path = dir.join(WEB_METRICS_FILE);
        assert!(!path.exists(), "nothing has been counted");
        metrics.downloaded(Some("0.97.0"), Platform::Linux);
        metrics.save().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let back = WebMetrics::open(&dir);
        assert_eq!(back.numbers().totals, metrics.numbers().totals);
        for bad in ["{\"schema\":", "{\"schema\":\"poz2.web-metrics.v9\"}"] {
            std::fs::write(&path, bad).unwrap();
            assert!(read_numbers(&dir).is_err());
            let fresh = WebMetrics::open(&dir);
            assert_eq!(fresh.numbers(), WebNumbers::default());
            assert_eq!(std::fs::read_to_string(dir.join("web_metrics.json.damaged")).unwrap(), bad);
            fresh.downloaded(None, Platform::Linux);
            fresh.save().unwrap();
            assert!(read_numbers(&dir).is_ok());
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
