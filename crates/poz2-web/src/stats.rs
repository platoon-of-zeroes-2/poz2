//! The maintainers' statistics: what [`crate::metrics`] counts on this site and what `poz2-server`
//! counts beside it, as one report. `GET /api/admin/stats`, the page at `/admin/stats` and
//! `poz2-web stats` all show this one.
//!
//! `server_metrics.json` is read field by field, so nothing else that may be in it gets out.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::http::escape_html;
use crate::metrics::{ByVersion, Counts, Daily, KEEP_DAYS, WebNumbers, day_name, read_file};
use crate::time::rfc3339;

/// What `poz2-server` writes in its data folder.
const SERVER_METRICS_FILE: &str = "server_metrics.json";
const SERVER_METRICS_SCHEMA: &str = "poz2.server-metrics.v1";
/// The server writes every minute. When it has not for this long it is not running.
const STALE_AFTER_SECS: i64 = 5 * 60;
const DAY: i64 = 86_400;
/// Days the page lists. The JSON has all of them.
const DAYS_ON_PAGE: usize = 30;

/// Kind of match, then mode.
type Matches = BTreeMap<String, Counts>;

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ServerFile {
    schema: String,
    updated_unix: i64,
    current_online: u64,
    current_online_by_version: Counts,
    active_players: Active,
    active_players_daily: Daily<u64>,
    versions_daily: Daily<Counts>,
    peak_concurrent_daily: Daily<u64>,
    matches_completed_daily: Daily<Matches>,
    totals: ServerTotals,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Active {
    day: String,
    dau: u64,
    wau: u64,
    mau: u64,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ServerTotals {
    since: String,
    peak_concurrent: u64,
    peak_concurrent_day: String,
    matches_completed: Matches,
}

/// Days are UTC, lists have the newest first.
#[derive(Debug, Serialize)]
pub struct Report {
    generated_at: String,
    today: String,
    downloads: Downloads,
    update_checks: UpdateChecks,
    /// `None` when there is nothing to read; `server_note` says why.
    server: Option<ServerReport>,
    server_note: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
struct Platforms {
    linux: u64,
    windows: u64,
    total: u64,
}

impl Platforms {
    fn of(counts: &Counts) -> Self {
        let on = |platform: &str| counts.get(platform).copied().unwrap_or_default();
        let (linux, windows) = (on("linux"), on("windows"));
        Self { linux, windows, total: linux + windows }
    }

    fn and(self, other: Self) -> Self {
        Self { linux: self.linux + other.linux, windows: self.windows + other.windows, total: self.total + other.total }
    }
}

#[derive(Debug, Serialize)]
struct Downloads {
    /// First day this site counted. GitHub's numbers go back to each release.
    since: String,
    github_updated_at: Option<String>,
    site: Platforms,
    github: Platforms,
    total: u64,
    by_release: Vec<ReleaseRow>,
    /// This site's only: GitHub has no numbers by day.
    daily: Vec<DownloadDay>,
}

#[derive(Debug, Serialize)]
struct ReleaseRow {
    version: String,
    site: Platforms,
    github: Platforms,
    total: u64,
}

#[derive(Debug, Serialize)]
struct DownloadDay {
    day: String,
    #[serde(flatten)]
    platforms: Platforms,
}

#[derive(Debug, Serialize)]
struct UpdateChecks {
    today: u64,
    last_7_days: u64,
    total: u64,
    /// Today's from the game itself.
    clients_today: Vec<ClientRow>,
    daily: Vec<CheckDay>,
}

#[derive(Debug, Serialize)]
struct ClientRow {
    version: String,
    linux: u64,
    windows: u64,
    /// Clients that do not say what they run on.
    unknown: u64,
}

#[derive(Debug, Serialize)]
struct CheckDay {
    day: String,
    all: u64,
    clients: u64,
}

#[derive(Debug, Serialize)]
struct ServerReport {
    since: String,
    updated_at: String,
    /// The server has not written for minutes, so it is down. `online_now` is `None` then.
    stale: bool,
    online_now: Option<u64>,
    online_by_version: Vec<VersionRow>,
    active: ActiveReport,
    peak_today: u64,
    peak_all_time: Peak,
    versions_today: Vec<VersionRow>,
    matches: MatchReport,
    daily: Vec<ServerDay>,
}

/// Different players of the 1, 7 and 30 days up to `day`.
#[derive(Debug, Serialize)]
struct ActiveReport {
    day: String,
    dau: u64,
    wau: u64,
    mau: u64,
}

#[derive(Debug, Serialize)]
struct Peak {
    players: u64,
    day: String,
}

#[derive(Debug, Serialize)]
struct VersionRow {
    version: String,
    players: u64,
}

#[derive(Debug, Serialize)]
struct MatchReport {
    today: Matches,
    last_7_days: Matches,
    total: Matches,
}

#[derive(Debug, Serialize)]
struct ServerDay {
    day: String,
    active_players: u64,
    peak_concurrent: u64,
    versions: Vec<VersionRow>,
    matches: Matches,
}

/// The newest version first, and after them what is no version.
fn newest_first<T>(rows: &mut [T], version: impl Fn(&T) -> &str) {
    rows.sort_by(|a, b| {
        let (a, b) = (version(a), version(b));
        poz2_version::parse_version(b).cmp(&poz2_version::parse_version(a)).then_with(|| a.cmp(b))
    });
}

fn version_rows(counts: Option<&Counts>) -> Vec<VersionRow> {
    let rows = counts.into_iter().flatten().map(|(version, players)| VersionRow { version: version.clone(), players: *players });
    let mut rows: Vec<VersionRow> = rows.collect();
    newest_first(&mut rows, |row| &row.version);
    rows
}

/// Today and the days before it, as far back as `first`, newest first.
fn days_since(first: Option<&String>, now: i64) -> Vec<String> {
    let Some(first) = first else { return Vec::new() };
    (0..KEEP_DAYS).map(|ago| day_name(now - ago * DAY)).take_while(|day| day >= first).collect()
}

fn add_matches(sum: &mut Matches, more: &Matches) {
    for (kind, modes) in more {
        for (mode, n) in modes {
            *sum.entry(kind.clone()).or_default().entry(mode.clone()).or_default() += n;
        }
    }
}

fn matches_in(matches: &Matches) -> u64 {
    matches.values().flat_map(BTreeMap::values).sum()
}

fn sum_of(versions: &ByVersion) -> Platforms {
    versions.values().map(Platforms::of).fold(Platforms::default(), Platforms::and)
}

/// `server_metrics.json` in `dir`. `Err` is why there is nothing to show.
fn read_server(dir: &Path) -> Result<ServerFile, String> {
    let bytes = read_file(&dir.join(SERVER_METRICS_FILE))
        .and_then(|bytes| bytes.ok_or_else(|| "the game server has not written one yet".into()));
    let file: ServerFile = bytes
        .and_then(|bytes| serde_json::from_slice(&bytes).map_err(|e| e.to_string()))
        .map_err(|why| format!("no {SERVER_METRICS_FILE}: {why}"))?;
    if file.schema == SERVER_METRICS_SCHEMA {
        Ok(file)
    } else {
        Err(format!("{SERVER_METRICS_FILE} has the schema {:?}, not {SERVER_METRICS_SCHEMA}", file.schema))
    }
}

impl Report {
    /// The report at `now`, in seconds since 1970. `server_dir` is the data folder of the
    /// `poz2-server`, if the site knows one.
    pub fn new(web: &WebNumbers, server_dir: Option<&Path>, now: i64) -> Self {
        let server = server_dir.ok_or_else(|| "the site runs without --ladder-dir".to_string()).and_then(read_server);
        let (server, server_note) = match server {
            Ok(file) => (Some(ServerReport::new(&file, now)), None),
            Err(why) => (None, Some(why)),
        };
        Report {
            generated_at: rfc3339(now),
            today: day_name(now),
            downloads: Downloads::new(web, now),
            update_checks: UpdateChecks::new(web, now),
            server,
            server_note,
        }
    }
}

impl Downloads {
    fn new(web: &WebNumbers, now: i64) -> Self {
        let releases = &web.github.releases;
        let versions: BTreeSet<&String> = web.totals.downloads.keys().chain(releases.keys()).collect();
        let row = |version: &String| {
            let site = web.totals.downloads.get(version).map(Platforms::of).unwrap_or_default();
            let github = releases.get(version).map(|r| Platforms::of(&r.downloads)).unwrap_or_default();
            ReleaseRow { version: version.clone(), site, github, total: site.total + github.total }
        };
        let mut by_release: Vec<ReleaseRow> = versions.into_iter().map(row).collect();
        newest_first(&mut by_release, |row| &row.version);
        let site = sum_of(&web.totals.downloads);
        let github = releases.values().map(|r| Platforms::of(&r.downloads)).fold(Platforms::default(), Platforms::and);
        let daily = days_since(web.downloads_daily.keys().next(), now).into_iter().map(|day| {
            let platforms = web.downloads_daily.get(&day).map(sum_of).unwrap_or_default();
            DownloadDay { day, platforms }
        });
        Downloads {
            since: web.totals.since.clone(),
            github_updated_at: web.github.updated_at.clone(),
            site,
            github,
            total: site.total + github.total,
            by_release,
            daily: daily.collect(),
        }
    }
}

impl UpdateChecks {
    fn new(web: &WebNumbers, now: i64) -> Self {
        let daily = &web.update_checks_daily;
        let rows = days_since(daily.keys().next(), now).into_iter().map(|day| {
            let checks = daily.get(&day);
            let clients = checks.map_or(0, |c| c.clients.values().flat_map(BTreeMap::values).sum());
            CheckDay { day, all: checks.map_or(0, |c| c.all), clients }
        });
        let rows: Vec<CheckDay> = rows.collect();
        let clients = daily.get(&day_name(now)).into_iter().flat_map(|checks| &checks.clients);
        let mut clients: Vec<ClientRow> = clients
            .map(|(version, systems)| {
                let on = |system: &str| systems.get(system).copied().unwrap_or_default();
                ClientRow { version: version.clone(), linux: on("linux"), windows: on("windows"), unknown: on("unknown") }
            })
            .collect();
        newest_first(&mut clients, |row| &row.version);
        UpdateChecks {
            today: rows.first().map_or(0, |day| day.all),
            last_7_days: rows.iter().take(7).map(|day| day.all).sum(),
            total: web.totals.update_checks,
            clients_today: clients,
            daily: rows,
        }
    }
}

impl ServerReport {
    fn new(file: &ServerFile, now: i64) -> Self {
        let stale = now - file.updated_unix > STALE_AFTER_SECS;
        let first = [
            file.active_players_daily.keys().next(),
            file.peak_concurrent_daily.keys().next(),
            file.matches_completed_daily.keys().next(),
        ];
        let daily: Vec<ServerDay> = days_since(first.into_iter().flatten().min(), now)
            .into_iter()
            .map(|day| ServerDay {
                active_players: file.active_players_daily.get(&day).copied().unwrap_or_default(),
                peak_concurrent: file.peak_concurrent_daily.get(&day).copied().unwrap_or_default(),
                versions: version_rows(file.versions_daily.get(&day)),
                matches: file.matches_completed_daily.get(&day).cloned().unwrap_or_default(),
                day,
            })
            .collect();
        let mut last_7_days = Matches::new();
        for day in daily.iter().take(7) {
            add_matches(&mut last_7_days, &day.matches);
        }
        let today = day_name(now);
        ServerReport {
            since: file.totals.since.clone(),
            updated_at: rfc3339(file.updated_unix),
            stale,
            online_now: (!stale).then_some(file.current_online),
            online_by_version: version_rows((!stale).then_some(&file.current_online_by_version)),
            active: ActiveReport {
                day: file.active_players.day.clone(),
                dau: file.active_players.dau,
                wau: file.active_players.wau,
                mau: file.active_players.mau,
            },
            peak_today: file.peak_concurrent_daily.get(&today).copied().unwrap_or_default(),
            peak_all_time: Peak { players: file.totals.peak_concurrent, day: file.totals.peak_concurrent_day.clone() },
            versions_today: version_rows(file.versions_daily.get(&today)),
            matches: MatchReport {
                today: file.matches_completed_daily.get(&today).cloned().unwrap_or_default(),
                last_7_days,
                total: file.totals.matches_completed.clone(),
            },
            daily,
        }
    }
}

const MODES: [&str; 4] = ["1v1", "2v2", "3v3", "4v4"];
const KINDS: [(&str, &str); 3] = [("automatch", "Automatch"), ("automatch_vs_ai", "Automatch against the AI"), ("custom", "Custom")];

/// A table. The first column is text and heads its row, the others are numbers.
fn table(heads: &[&str], rows: impl IntoIterator<Item = Vec<String>>) -> String {
    let rows: String = rows
        .into_iter()
        .map(|row| {
            let cells = row.iter().enumerate().map(|(i, cell)| {
                let cell = escape_html(cell);
                if i == 0 { format!("<th scope=\"row\">{cell}</th>") } else { format!("<td>{cell}</td>") }
            });
            format!("<tr>{}</tr>\n", cells.collect::<String>())
        })
        .collect();
    if rows.is_empty() {
        return "    <p class=\"board-status\">Nothing yet.</p>\n".into();
    }
    let heads: String = heads.iter().map(|head| format!("<th scope=\"col\">{}</th>", escape_html(head))).collect();
    format!(
        "    <div class=\"table-scroll\"><table class=\"ladder stats\"><thead><tr>{heads}</tr></thead>\n<tbody>\n{rows}</tbody></table></div>\n"
    )
}

fn tiles(tiles: &[(&str, String)]) -> String {
    let tiles = tiles.iter().map(|(name, value)| format!("<div><dt>{}</dt><dd>{}</dd></div>", escape_html(name), escape_html(value)));
    format!("    <dl class=\"stat-tiles\">{}</dl>\n", tiles.collect::<String>())
}

fn plate(id: &str, title: &str, note: &str, body: &str) -> String {
    format!(
        "  <section class=\"plate\" aria-labelledby=\"{id}\">\n    <h2 class=\"plate-title\" id=\"{id}\"><span>{title}</span></h2>\n    <p class=\"board-status\">{}</p>\n{body}  </section>\n",
        escape_html(note)
    )
}

fn sub_title(title: &str) -> String {
    format!("    <h3 class=\"sub-title\">{title}</h3>\n")
}

fn or_none(text: &str) -> &str {
    if text.is_empty() { "none yet" } else { text }
}

impl Report {
    /// The page's sections.
    pub(crate) fn html(&self) -> String {
        let server = match &self.server {
            Some(server) => server.html(),
            None => plate("players", "Players", self.server_note.as_deref().unwrap_or_default(), ""),
        };
        let mut out = format!(
            "  <div class=\"page-head\"><h1>Statistics</h1><p class=\"board-status\">As of {}. Days are UTC. Nothing here says who anybody is.</p></div>\n",
            escape_html(&self.generated_at)
        );
        out.push_str(&server);
        out.push_str(&self.downloads.html());
        out.push_str(&self.update_checks.html());
        out
    }
}

impl ServerReport {
    fn html(&self) -> String {
        let note = if self.stale {
            format!("The game server has not written since {}: it is not running, and these are its last numbers.", self.updated_at)
        } else {
            format!("Counted since {}. WAU and MAU are different players of the last 7 and 30 days.", or_none(&self.since))
        };
        let mut body = tiles(&[
            ("Online now", self.online_now.map_or("unknown".into(), |n| n.to_string())),
            ("Today (DAU)", self.active.dau.to_string()),
            ("7 days (WAU)", self.active.wau.to_string()),
            ("30 days (MAU)", self.active.mau.to_string()),
            ("Peak today", self.peak_today.to_string()),
            ("Peak ever", self.peak_all_time.players.to_string()),
        ]);
        body += &sub_title("Versions");
        let names: BTreeSet<&str> = self.online_by_version.iter().chain(&self.versions_today).map(|row| row.version.as_str()).collect();
        let mut names: Vec<&str> = names.into_iter().collect();
        newest_first(&mut names, |name| name);
        let on = |rows: &[VersionRow], version: &str| rows.iter().find(|r| r.version == version).map_or(0, |r| r.players).to_string();
        let rows = names.into_iter().map(|v| vec![v.to_string(), on(&self.online_by_version, v), on(&self.versions_today, v)]);
        body += &table(&["Version", "Online now", "Today"], rows);
        body += &sub_title("Matches played to the end");
        body += &table(&["Matches", "1v1", "2v2", "3v3", "4v4", "All"], self.match_rows());
        body += &sub_title("By day");
        let days = self.daily.iter().take(DAYS_ON_PAGE).map(|day| {
            let kind = |kind: &str| day.matches.get(kind).map_or(0, |modes| modes.values().sum::<u64>()).to_string();
            let versions: Vec<String> = day.versions.iter().map(|v| format!("{} ({})", v.version, v.players)).collect();
            let mut row = vec![day.day.clone(), day.active_players.to_string(), day.peak_concurrent.to_string()];
            row.extend(KINDS.iter().map(|(name, _)| kind(name)));
            row.push(versions.join(", "));
            row
        });
        body += &table(&["Day", "Players", "Peak", "Automatch", "Against the AI", "Custom", "Players by version"], days);
        plate("players", "Players", &note, &body)
    }

    fn match_rows(&self) -> Vec<Vec<String>> {
        let mut rows = Vec::new();
        for (when, matches) in [("today", &self.matches.today), ("last 7 days", &self.matches.last_7_days), ("ever", &self.matches.total)] {
            for (kind, name) in KINDS {
                let Some(modes) = matches.get(kind) else { continue };
                let mut row = vec![format!("{name}, {when}")];
                row.extend(MODES.iter().map(|mode| modes.get(*mode).copied().unwrap_or_default().to_string()));
                row.push(modes.values().sum::<u64>().to_string());
                rows.push(row);
            }
            if matches.len() > 1 {
                let mut row = vec![format!("All, {when}")];
                let of = |mode: &str| matches.values().filter_map(|modes| modes.get(mode)).sum::<u64>().to_string();
                row.extend(MODES.iter().map(|mode| of(mode)));
                row.push(matches_in(matches).to_string());
                rows.push(row);
            }
        }
        rows
    }
}

impl Downloads {
    fn html(&self) -> String {
        let note = format!(
            "This site has counted since {}; GitHub's numbers go back to each release and are from {}. Updates the game fetches here by itself are in it, those of friend bundles are not.",
            or_none(&self.since),
            self.github_updated_at.as_deref().unwrap_or("none yet")
        );
        let mut body = tiles(&[
            ("All downloads", self.total.to_string()),
            ("From this site", self.site.total.to_string()),
            ("From GitHub", self.github.total.to_string()),
            ("Windows", (self.site.windows + self.github.windows).to_string()),
            ("Linux", (self.site.linux + self.github.linux).to_string()),
        ]);
        body += &sub_title("By release");
        let rows = self.by_release.iter().map(|row| {
            let numbers = [row.site.windows, row.site.linux, row.github.windows, row.github.linux, row.total];
            std::iter::once(row.version.clone()).chain(numbers.iter().map(u64::to_string)).collect()
        });
        body += &table(&["Release", "Site, Windows", "Site, Linux", "GitHub, Windows", "GitHub, Linux", "All"], rows);
        body += &sub_title("From this site by day");
        let days = self.daily.iter().take(DAYS_ON_PAGE);
        let days = days.map(|d| vec![d.day.clone(), d.platforms.windows.to_string(), d.platforms.linux.to_string(), d.platforms.total.to_string()]);
        body += &table(&["Day", "Windows", "Linux", "All"], days);
        plate("downloads", "Downloads", &note, &body)
    }
}

impl UpdateChecks {
    fn html(&self) -> String {
        let mut body = tiles(&[
            ("Today", self.today.to_string()),
            ("Last 7 days", self.last_7_days.to_string()),
            ("Ever", self.total.to_string()),
        ]);
        body += &sub_title("Today, from the game");
        let rows = self.clients_today.iter();
        let rows = rows.map(|c| vec![c.version.clone(), c.windows.to_string(), c.linux.to_string(), c.unknown.to_string()]);
        body += &table(&["Version", "Windows", "Linux", "Not said"], rows);
        body += &sub_title("By day");
        let days = self.daily.iter().take(DAYS_ON_PAGE).map(|d| vec![d.day.clone(), d.clients.to_string(), d.all.to_string()]);
        body += &table(&["Day", "From the game", "All"], days);
        plate("checks", "Update checks", "Requests for the public release manifest: the game makes one when it starts. Copies from a friend bundle ask elsewhere and are not in here.", &body)
    }
}
