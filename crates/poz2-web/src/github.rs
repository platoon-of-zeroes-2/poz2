//! The project's GitHub issues, for the bug desk's "Known Issues & Fixes".
//!
//! One background thread asks GitHub every [`TTL`] and keeps the answer in memory and on disk
//! ([`CACHE_FILE`]). Visitors only ever read that copy, so page views cost GitHub nothing, a
//! restart shows the last list at once, and an outage shows it marked `stale`.
//!
//! What GitHub sends is text anybody with an account can write. Only the fields of [`Issue`]
//! get through, cleaned and cut to length; the page puts them in as text, never as HTML.
//! GitHub sits behind [`IssueSource`], so tests stay offline.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use axum::body::Bytes;
use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::https;
use crate::metrics::ReleaseSource;
use crate::store::write_atomic;
use crate::time::now_rfc3339;

const ISSUES_API: &str = "https://api.github.com/repos/platoon-of-zeroes/poz2/issues";
const RELEASES_API: &str = "https://api.github.com/repos/platoon-of-zeroes/poz2/releases?per_page=20";
const ISSUES_PAGE: &str = "https://github.com/platoon-of-zeroes/poz2/issues";

/// How often GitHub is asked.
pub const TTL: Duration = Duration::from_secs(5 * 60);
/// The last good list, inside the data folder.
pub const CACHE_FILE: &str = "github_issues_cache.json";

const TIMEOUT: Duration = Duration::from_secs(15);
/// The most GitHub gives per request.
const PER_PAGE: usize = 100;
/// Most requests per look. Without a token GitHub allows 60 an hour: 12 looks of 5.
const MAX_PAGES: u32 = 5;
/// 100 issues with the longest texts GitHub allows come to about 7 MB.
const MAX_PAGE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_CACHE_BYTES: u64 = 4 * 1024 * 1024;

const MAX_TITLE: usize = 200;
const MAX_EXCERPT: usize = 240;
/// How much of an issue's text is looked at for its excerpt.
const MAX_BODY_READ: usize = 8 * 1024;
const MAX_LABELS: usize = 8;
const MAX_LABEL: usize = 40;

/// What GitHub said to one request.
pub enum Answer {
    /// Nothing changed since the list with the `ETag` that was sent along.
    NotModified,
    Page { etag: Option<String>, body: Vec<u8> },
}

/// Where the issues come from. Called on a thread that may block.
pub trait IssueSource: Send + Sync {
    /// Page `page` (from 1) of all issues, the latest change first.
    fn page(&self, page: u32, etag: Option<&str>) -> Result<Answer, String>;
}

/// The real GitHub.
#[derive(Default)]
pub struct Online {
    token: Option<String>,
}

impl Online {
    /// With a token (never printed) GitHub allows more requests; the list is public either way.
    pub fn with_token(token: &str) -> Result<Self, String> {
        let token = token.trim();
        if token.is_empty() || !token.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("a GitHub token is one line of printable ASCII".into());
        }
        Ok(Online { token: Some(token.to_string()) })
    }

    fn get(&self, url: &str, etag: Option<&str>) -> Result<ureq::http::Response<ureq::Body>, String> {
        let mut request = https::agent(TIMEOUT)?
            .get(url)
            .header("accept", "application/vnd.github+json")
            .header("x-github-api-version", "2022-11-28");
        if let Some(etag) = etag {
            request = request.header("if-none-match", etag);
        }
        if let Some(token) = &self.token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        request.call().map_err(|e| e.to_string())
    }
}

impl ReleaseSource for Online {
    fn releases(&self) -> Result<Vec<u8>, String> {
        let res = self.get(RELEASES_API, None)?;
        match res.status().as_u16() {
            200 => https::body(res, MAX_PAGE_BYTES),
            other => Err(format!("unexpected status {other}")),
        }
    }
}

impl IssueSource for Online {
    fn page(&self, page: u32, etag: Option<&str>) -> Result<Answer, String> {
        let res = self.get(&page_url(page), etag)?;
        match res.status().as_u16() {
            200 => {
                let etag = res.headers().get("etag").and_then(|v| v.to_str().ok()).map(str::to_string);
                Ok(Answer::Page { etag, body: https::body(res, MAX_PAGE_BYTES)? })
            }
            304 => Ok(Answer::NotModified),
            other => Err(format!("unexpected status {other}")),
        }
    }
}

fn page_url(page: u32) -> String {
    let first = format!("{ISSUES_API}?state=all&per_page={PER_PAGE}&sort=updated&direction=desc");
    if page > 1 { format!("{first}&page={page}") } else { first }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Open,
    Closed,
}

/// Why an issue was closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StateReason {
    Completed,
    NotPlanned,
    Duplicate,
    Reopened,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Label {
    pub name: String,
    /// Six lower-case hex digits, or nothing.
    pub color: Option<String>,
}

/// What the site shows of an issue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    pub number: u64,
    pub title: String,
    pub state: State,
    pub state_reason: Option<StateReason>,
    pub labels: Vec<Label>,
    /// Built from the number, never taken from the answer.
    pub html_url: String,
    pub updated_at: String,
    pub comments: u32,
    /// The start of the text, without its Markdown.
    pub excerpt: String,
}

#[derive(Deserialize)]
struct RawIssue {
    number: u64,
    title: String,
    state: String,
    state_reason: Option<String>,
    #[serde(default)]
    labels: Vec<RawLabel>,
    body: Option<String>,
    updated_at: String,
    #[serde(default)]
    comments: u32,
    /// GitHub lists pull requests as issues; only they have this field.
    pull_request: Option<IgnoredAny>,
}

#[derive(Deserialize)]
struct RawLabel {
    name: String,
    color: Option<String>,
}

impl From<RawIssue> for Issue {
    fn from(raw: RawIssue) -> Self {
        let labels = raw.labels.iter().take(MAX_LABELS).map(|l| Label {
            name: one_line(&l.name, MAX_LABEL),
            color: l.color.as_deref().and_then(hex_color),
        });
        Issue {
            number: raw.number,
            title: one_line(&raw.title, MAX_TITLE),
            state: if raw.state == "open" { State::Open } else { State::Closed },
            state_reason: match raw.state_reason.as_deref() {
                Some("completed") => Some(StateReason::Completed),
                Some("not_planned") => Some(StateReason::NotPlanned),
                Some("duplicate") => Some(StateReason::Duplicate),
                Some("reopened") => Some(StateReason::Reopened),
                _ => None,
            },
            labels: labels.collect(),
            html_url: format!("{ISSUES_PAGE}/{}", raw.number),
            updated_at: one_line(&raw.updated_at, 32),
            comments: raw.comments,
            excerpt: excerpt(raw.body.as_deref().unwrap_or("")),
        }
    }
}

fn hex_color(text: &str) -> Option<String> {
    (text.len() == 6 && text.bytes().all(|b| b.is_ascii_hexdigit())).then(|| text.to_ascii_lowercase())
}

/// Marks that turn the reading direction or show nothing: they can make one text look like
/// another.
fn is_invisible(c: char) -> bool {
    matches!(c, '\u{061c}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

/// `text` on one line, at most `max` characters, cut between words where there is a gap.
fn one_line(text: &str, max: usize) -> String {
    let spaced: String = text.chars().filter(|c| !is_invisible(*c)).map(|c| if c.is_control() { ' ' } else { c }).collect();
    let line = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= max {
        return line;
    }
    let cut: String = line.chars().take(max.saturating_sub(1)).collect();
    let end = cut.rfind(' ').filter(|at| *at > cut.len() / 2).unwrap_or(cut.len());
    format!("{}\u{2026}", cut[..end].trim_end_matches([' ', ',', ';', ':', '.']))
}

/// The start of a Markdown text as plain text: no headings, code blocks, comments, pictures or
/// tags. It only has to read well; that it is shown as text is what makes it safe.
fn excerpt(markdown: &str) -> String {
    let mut text: String = markdown.chars().take(MAX_BODY_READ).collect();
    while let Some(start) = text.find("<!--") {
        let end = text[start..].find("-->").map_or(text.len(), |at| start + at + 3);
        text.replace_range(start..end, "");
    }
    let mut out = String::new();
    let mut in_code = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with("```") || line.starts_with("~~~") {
            in_code = !in_code;
            continue;
        }
        let heading = line.starts_with('#') && line.trim_start_matches('#').starts_with(' ');
        let rule = line.chars().all(|c| matches!(c, '-' | '=' | '*' | '_' | '|' | ':' | ' '));
        if in_code || heading || rule {
            continue;
        }
        out.push(' ');
        out.push_str(&plain(without_marker(line)));
        if out.len() > MAX_EXCERPT * 8 {
            break;
        }
    }
    one_line(&out, MAX_EXCERPT)
}

/// `line` without what makes it a quote, a list entry or a checkbox.
fn without_marker(line: &str) -> &str {
    let line = line.trim_start_matches(['>', ' ']);
    let entry = ["- ", "* ", "+ "].iter().find_map(|m| line.strip_prefix(m)).unwrap_or(line);
    ["[ ] ", "[x] ", "[X] "].iter().find_map(|m| entry.strip_prefix(m)).unwrap_or(entry)
}

/// `line` without bold and code marks and HTML tags. A link leaves its text, a picture nothing.
fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        if let Some((_, after)) = rest.strip_prefix("![").and_then(link) {
            rest = after;
        } else if let Some((text, after)) = rest.strip_prefix('[').and_then(link) {
            out.push_str(text);
            rest = after;
        } else if let Some(after) = after_tag(rest) {
            out.push(' ');
            rest = after;
        } else if let Some(after) = rest.strip_prefix("**").or_else(|| rest.strip_prefix('`')) {
            rest = after;
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// `text](address)...` as the text and what follows.
fn link(rest: &str) -> Option<(&str, &str)> {
    let (text, address) = rest.split_once("](")?;
    let (_, after) = address.split_once(')')?;
    (!text.contains('[')).then_some((text, after))
}

/// What follows the HTML tag `rest` begins with.
fn after_tag(rest: &str) -> Option<&str> {
    let inside = rest.strip_prefix('<')?;
    let name = inside.strip_prefix('/').unwrap_or(inside);
    if !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    inside.split_once('>').map(|(_, after)| after)
}

/// The kept list, as it lies on disk.
#[derive(Default, Serialize, Deserialize)]
struct Snapshot {
    /// The build that wrote it. Another one may clean or keep other things, so it asks GitHub
    /// for the whole list again instead of "anything new?".
    written_by: String,
    etag: Option<String>,
    /// When GitHub last confirmed the list.
    updated_at: Option<String>,
    issues: Vec<Issue>,
}

struct Kept {
    snapshot: Snapshot,
    /// The answer to `GET /api/issues`, written once per look instead of once per visitor.
    json: Bytes,
}

impl Kept {
    fn new(snapshot: Snapshot, stale: bool) -> Self {
        let json = json!({ "issues": snapshot.issues, "updated_at": snapshot.updated_at, "stale": stale });
        Kept { json: json.to_string().into(), snapshot }
    }
}

/// The issues as the site shows them.
pub struct IssueBoard {
    cache: PathBuf,
    kept: Mutex<Kept>,
}

impl IssueBoard {
    /// The list as last kept in `data_dir`: stale until [`Self::refresh`] works. Without a
    /// usable file it is empty.
    pub fn open(data_dir: &Path) -> Self {
        let cache = data_dir.join(CACHE_FILE);
        let snapshot = read_cache(&cache).unwrap_or_else(|why| {
            eprintln!("poz2-web: starting without the kept GitHub issues: {why}");
            Snapshot::default()
        });
        IssueBoard { cache, kept: Mutex::new(Kept::new(snapshot, true)) }
    }

    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `{"issues": [...], "updated_at", "stale"}`.
    pub fn json(&self) -> Bytes {
        self.kept().json.clone()
    }

    /// Ask `source` for news. When that fails the old list stays, marked stale.
    pub fn refresh(&self, source: &dyn IssueSource) -> Result<(), String> {
        let build = poz2_version::VERSION_WITH_SHA;
        let etag = Some(&self.kept().snapshot).filter(|s| s.written_by == build).and_then(|s| s.etag.clone());
        let fetched = fetch(source, etag.as_deref());
        let mut kept = self.kept();
        let mut snapshot = std::mem::take(&mut kept.snapshot);
        let now = Some(now_rfc3339());
        let outcome = match fetched {
            Ok(None) => {
                snapshot.updated_at = now;
                Ok(false)
            }
            Ok(Some((etag, issues))) => {
                snapshot = Snapshot { written_by: build.to_string(), etag, updated_at: now, issues };
                Ok(true)
            }
            Err(why) => Err(why),
        };
        *kept = Kept::new(snapshot, outcome.is_err());
        if outcome? {
            let bytes = serde_json::to_vec(&kept.snapshot).map_err(std::io::Error::other);
            drop(kept);
            if let Err(e) = bytes.and_then(|bytes| write_atomic(&self.cache, &bytes)) {
                eprintln!("poz2-web: could not keep the GitHub issues on disk: {e}");
            }
        }
        Ok(())
    }
}

fn read_cache(path: &Path) -> Result<Snapshot, String> {
    match std::fs::metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Snapshot::default()),
        Ok(m) if m.len() > MAX_CACHE_BYTES => return Err("the file is too large".into()),
        _ => {}
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

/// The `ETag` of the first page, and the issues of all pages.
type WholeList = (Option<String>, Vec<Issue>);

/// The whole list, or `None` when nothing changed since the one with this `etag`.
///
/// The first page alone tells whether anything changed: whatever is changed moves to its top.
fn fetch(source: &dyn IssueSource, etag: Option<&str>) -> Result<Option<WholeList>, String> {
    let mut first_etag = None;
    let mut issues: Vec<Issue> = Vec::new();
    // An issue that changes between two requests moves the others down, onto the next page.
    let mut seen = HashSet::new();
    for page in 1..=MAX_PAGES {
        let body = match source.page(page, etag.filter(|_| page == 1))? {
            Answer::NotModified if page == 1 && etag.is_some() => return Ok(None),
            Answer::NotModified => return Err("\"not modified\" without having been asked".into()),
            Answer::Page { etag, body } => {
                if page == 1 {
                    first_etag = etag;
                }
                body
            }
        };
        let raw: Vec<RawIssue> = serde_json::from_slice(&body).map_err(|e| format!("unexpected answer ({e})"))?;
        let last = raw.len() < PER_PAGE;
        issues.extend(raw.into_iter().filter(|i| i.pull_request.is_none() && seen.insert(i.number)).map(Issue::from));
        if last {
            break;
        }
        if page == MAX_PAGES {
            eprintln!("poz2-web: GitHub has more issues than the {} latest; the rest is not shown", MAX_PAGES as usize * PER_PAGE);
        }
    }
    Ok(Some((first_etag, issues)))
}

/// Keep `board` up to date from a thread of its own, for as long as the program runs.
pub fn watch(board: Arc<IssueBoard>, source: Arc<dyn IssueSource>) -> std::io::Result<()> {
    let look = move || {
        let mut failing = false;
        loop {
            let outcome = board.refresh(&*source);
            // Once per outage, not every five minutes.
            match &outcome {
                Ok(()) if failing => eprintln!("poz2-web: GitHub issues are up to date again"),
                Err(why) if !failing => eprintln!("poz2-web: showing the last known GitHub issues: {why}"),
                _ => {}
            }
            failing = outcome.is_err();
            std::thread::sleep(TTL);
        }
    };
    std::thread::Builder::new().name("github-issues".into()).spawn(look).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_for_every_issue_latest_change_first() {
        let first = "https://api.github.com/repos/platoon-of-zeroes/poz2/issues?state=all&per_page=100&sort=updated&direction=desc";
        assert_eq!(page_url(1), first);
        assert_eq!(page_url(3), format!("{first}&page=3"));
    }

    #[test]
    fn a_token_is_one_printable_line() {
        assert_eq!(Online::with_token(" abc_123\n").unwrap().token.as_deref(), Some("abc_123"));
        for bad in ["", " \n", "two words", "two\nlines", "h\u{e9}"] {
            assert!(Online::with_token(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn excerpts_are_plain_text() {
        for (markdown, text) in [
            ("## Summary\r\n\r\nTanks **stop** at `walls`.\r\n", "Tanks stop at walls."),
            ("<!-- Fill in\nthis form -->\nIt froze.", "It froze."),
            ("<!-- never closed", ""),
            ("- [x] one\n- [ ] two\n* three\n> four", "one two three four"),
            ("See [the log](https://example.org/a) ![shot](https://example.org/b.png) here", "See the log here"),
            ("Before\n```\nlet x = 1;\n```\nafter\n---\n| --- | --- |", "Before after"),
            ("<img src=x onerror=alert(1)>Hi <b>there</b>", "Hi there"),
            ("5 < 6 and [brackets] stay, as do snake_case and #158", "5 < 6 and [brackets] stay, as do snake_case and #158"),
            ("evil \u{202e}txt\u{200b}\u{7}!", "evil txt !"),
            ("", ""),
        ] {
            assert_eq!(excerpt(markdown), text, "{markdown:?}");
        }
        for long in ["[".repeat(60_000), "![](".repeat(20_000), "<a".repeat(30_000), "\u{1F600}".repeat(60_000), "word ".repeat(9_000)] {
            assert!(excerpt(&long).chars().count() <= MAX_EXCERPT);
        }
    }

    #[test]
    fn long_lines_are_cut_between_words() {
        assert_eq!(one_line("one two three", 13), "one two three");
        assert_eq!(one_line("one two, three", 12), "one two\u{2026}");
        assert_eq!(one_line("abcdefghij", 5), "abcd\u{2026}");
        assert_eq!(one_line(" a\n\tb ", 9), "a b");
    }

    #[test]
    fn only_real_colors_get_through() {
        assert_eq!(hex_color("D73A4A").as_deref(), Some("d73a4a"));
        for bad in ["", "fff", "#d73a4a", "d73a4g", "red;x:", "d73a4a0"] {
            assert_eq!(hex_color(bad), None, "{bad:?}");
        }
    }
}
