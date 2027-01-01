//! `poz2-web`: serve the bug-report site and the leaderboards, or triage reports from the command line.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use clap::builder::{OsStringValueParser, TypedValueParser};
use clap::{Parser, Subcommand};
use poz2_web::encyclopedia::Codex;
use poz2_web::github::Online;
use poz2_web::http::parse_public_url;
use poz2_web::metrics::{read_numbers, unix_now};
use poz2_web::{AppConfig, Ladder, LinkConfig, Report, Status, Store, UpdateConfig};

const DEFAULT_DATA_DIR: &str = "/var/lib/poz2/bugs";
/// Where `poz2-server` keeps its data.
const DEFAULT_LADDER_DIR: &str = "/var/lib/poz2";

#[derive(Parser)]
#[command(
    name = "poz2-web",
    version = poz2_version::VERSION_WITH_SHA,
    about = "POZ2 bug-report website and triage CLI"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Serve the website.
    Serve {
        #[arg(long, default_value = "0.0.0.0:8080")]
        bind: SocketAddr,
        #[arg(long, default_value = DEFAULT_DATA_DIR)]
        data_dir: PathBuf,
        /// Folder holding `manifest.json` and the client builds it names (Milestone 67).
        /// With `--update-token-file`, turns on the token-gated `/api/update/*` endpoints.
        #[arg(long)]
        releases_dir: Option<PathBuf>,
        /// File holding the update token (one line, mode 0640). Never printed.
        #[arg(long)]
        update_token_file: Option<PathBuf>,
        /// The data folder of the `poz2-server` whose leaderboards and match history to show
        /// at `/ladder`. An empty value turns them off.
        #[arg(long, default_value = DEFAULT_LADDER_DIR, value_parser = maybe_path())]
        ladder_dir: PathBuf,
        /// Optional folder holding `gallery.json` and public gameplay screenshots served at `/media/*`.
        #[arg(long)]
        media_dir: Option<PathBuf>,
        /// The site's public address, e.g. `https://poz2.org`: where Steam sends players back to
        /// after they sign in at `/link`. Without it, the `Host` of each request is used.
        #[arg(long, value_parser = parse_public_url)]
        public_url: Option<String>,
        /// Optional file holding a GitHub token (one line, mode 0640), for a higher request
        /// limit when fetching the project's public issues. Never printed.
        #[arg(long)]
        github_token_file: Option<PathBuf>,
        /// Optional file with the stats of the retail game for the encyclopedia, written by
        /// `poz2 export-encyclopedia-stats`. Without one it shows POZ2's built-in estimates.
        #[arg(long, env = "POZ2_WEB_STATS_JSON", value_parser = maybe_path())]
        stats_json: Option<PathBuf>,
    },
    /// List reports, newest first.
    List {
        #[arg(long, default_value = DEFAULT_DATA_DIR)]
        data_dir: PathBuf,
        /// new, triaged, in_progress, fixed or wontfix (default: all)
        #[arg(long)]
        status: Option<Status>,
        /// Print JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// Print one report as JSON.
    Show {
        id: String,
        #[arg(long, default_value = DEFAULT_DATA_DIR)]
        data_dir: PathBuf,
    },
    /// Change a report's triage fields.
    Update {
        id: String,
        #[arg(long, default_value = DEFAULT_DATA_DIR)]
        data_dir: PathBuf,
        #[arg(long)]
        status: Option<Status>,
        /// Linked bug, e.g. BUG-179 ("" clears it).
        #[arg(long)]
        bug_id: Option<String>,
        /// Commit that fixed it ("" clears it).
        #[arg(long)]
        fixed_in: Option<String>,
        /// Triage note ("" clears it).
        #[arg(long)]
        note: Option<String>,
    },
    /// Print the statistics as JSON: downloads, update checks, players, versions and matches.
    /// `scripts/poz2-stats` makes tables of them.
    Stats {
        #[arg(long, default_value = DEFAULT_DATA_DIR)]
        data_dir: PathBuf,
        /// The data folder of the `poz2-server`.
        #[arg(long, default_value = DEFAULT_LADDER_DIR, value_parser = maybe_path())]
        ladder_dir: PathBuf,
    },
    /// Delete a report and its attachments (spam, test reports).
    Delete {
        id: String,
        #[arg(long, default_value = DEFAULT_DATA_DIR)]
        data_dir: PathBuf,
    },
}

/// A path that may be empty, for "none": the parser clap has for paths refuses that.
fn maybe_path() -> impl TypedValueParser<Value = PathBuf> {
    OsStringValueParser::new().map(PathBuf::from)
}

fn open(data_dir: &PathBuf) -> Result<Store> {
    Store::open(data_dir).with_context(|| format!("opening {}", data_dir.display()))
}

fn optional(field: &str, value: Option<String>, max: usize) -> Result<Option<Option<String>>> {
    let Some(v) = value else { return Ok(None) };
    let v = poz2_web::validate::clean_text(field, &v, max, true).map_err(anyhow::Error::msg)?;
    Ok(Some(if v.is_empty() { None } else { Some(v) }))
}

fn truncate(s: &str, n: usize) -> String {
    let one_line = s.replace('\n', " ");
    if one_line.chars().count() <= n {
        one_line
    } else {
        one_line
            .chars()
            .take(n.saturating_sub(1))
            .collect::<String>()
            + "…"
    }
}

fn print_table(reports: &[Report]) {
    if reports.is_empty() {
        println!("(no reports)");
        return;
    }
    println!(
        "{:<9} {:<11} {:<15} {:<22} {:<14} {:<20} TITLE",
        "ID", "STATUS", "SEVERITY", "CATEGORY", "REPORTER", "CREATED"
    );
    for r in reports {
        println!(
            "{:<9} {:<11} {:<15} {:<22} {:<14} {:<20} {}{}",
            r.id,
            r.status.as_str(),
            truncate(&r.severity, 15),
            truncate(&r.category, 22),
            truncate(&r.reporter, 14),
            r.created_at,
            truncate(&r.title, 70),
            r.bug_id
                .as_deref()
                .map(|b| format!(" [{b}]"))
                .unwrap_or_default(),
        );
    }
}

/// The release-distribution config, or `None` (endpoints answer 404). A missing or bad
/// token file only switches the feature off: the bug-report site keeps serving. Messages
/// never contain the token.
fn update_config(
    releases_dir: Option<PathBuf>,
    token_file: Option<PathBuf>,
) -> Option<UpdateConfig> {
    match (releases_dir, token_file) {
        (None, None) => None,
        (Some(dir), Some(file)) => {
            warn_if_token_file_is_open(&file);
            match UpdateConfig::from_files(&dir, &file) {
                Ok(cfg) => Some(cfg),
                Err(e) => {
                    eprintln!("poz2-web: client releases disabled: {e:#}");
                    None
                }
            }
        }
        _ => {
            eprintln!(
                "poz2-web: client releases disabled: give both --releases-dir and \
                 --update-token-file"
            );
            None
        }
    }
}

/// GitHub, with the token if there is a usable one. The issues are public, so without it they
/// still come. Messages never contain the token.
fn github(token_file: Option<PathBuf>) -> Online {
    let Some(file) = token_file else { return Online::default() };
    warn_if_token_file_is_open(&file);
    let token = std::fs::read_to_string(&file).map_err(|e| e.to_string());
    token.and_then(|t| Online::with_token(&t)).unwrap_or_else(|e| {
        eprintln!("poz2-web: asking GitHub without a token: {}: {e}", file.display());
        Online::default()
    })
}

/// What the encyclopedia shows: the stats in `file`, or the built-in estimates. A missing or bad
/// file is no reason to take the rest of the site down, and the page says which of the two it has.
fn codex(file: Option<PathBuf>) -> Codex {
    let Some(file) = file.filter(|f| !f.as_os_str().is_empty()) else { return Codex::default() };
    match Codex::open(&file) {
        Ok(codex) => {
            eprintln!("poz2-web: encyclopedia stats from {}", file.display());
            codex
        }
        Err(e) => {
            eprintln!("poz2-web: the encyclopedia shows estimates: {}: {e}", file.display());
            Codex::default()
        }
    }
}

#[cfg(unix)]
fn warn_if_token_file_is_open(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(m) = std::fs::metadata(path)
        && m.permissions().mode() & 0o007 != 0
    {
        eprintln!(
            "poz2-web: warning: {} is readable by other users; use mode 0640",
            path.display()
        );
    }
}

#[cfg(not(unix))]
fn warn_if_token_file_is_open(_path: &std::path::Path) {}

fn run(cli: Cli) -> Result<()> {
    match cli.cmd {
        Cmd::Serve {
            bind,
            data_dir,
            releases_dir,
            update_token_file,
            ladder_dir,
            media_dir,
            public_url,
            github_token_file,
            stats_json,
        } => {
            let store = open(&data_dir)?;
            let updates = update_config(releases_dir, update_token_file);
            let ladder = (!ladder_dir.as_os_str().is_empty()).then(|| Ladder::new(&ladder_dir));
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?;
            rt.block_on(poz2_web::http::serve(
                bind,
                store,
                AppConfig { codex: codex(stats_json), ..AppConfig::default() },
                updates,
                ladder,
                media_dir,
                LinkConfig { public_url, ..LinkConfig::default() },
                Arc::new(github(github_token_file)),
            ))
        }
        Cmd::List {
            data_dir,
            status,
            json,
        } => {
            let reports = open(&data_dir)?.list(status)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&reports)?);
            } else {
                print_table(&reports);
            }
            Ok(())
        }
        Cmd::Show { id, data_dir } => match open(&data_dir)?.get(&id)? {
            Some(r) => {
                println!("{}", serde_json::to_string_pretty(&r)?);
                Ok(())
            }
            None => bail!("no report {id}"),
        },
        Cmd::Update {
            id,
            data_dir,
            status,
            bug_id,
            fixed_in,
            note,
        } => {
            let bug_id = optional("bug id", bug_id, 32)?;
            let fixed_in = optional("fixed-in", fixed_in, 64)?;
            let note = optional("note", note, 2000)?;
            if status.is_none() && bug_id.is_none() && fixed_in.is_none() && note.is_none() {
                bail!("nothing to change: give --status, --bug-id, --fixed-in or --note");
            }
            let updated = open(&data_dir)?.update(&id, |r| {
                if let Some(s) = status {
                    r.status = s;
                }
                if let Some(v) = bug_id {
                    r.bug_id = v;
                }
                if let Some(v) = fixed_in {
                    r.fixed_in = v;
                }
                if let Some(v) = note {
                    r.triage_note = v;
                }
            })?;
            match updated {
                Some(r) => {
                    println!("{}", serde_json::to_string_pretty(&r)?);
                    Ok(())
                }
                None => bail!("no report {id}"),
            }
        }
        Cmd::Stats { data_dir, ladder_dir } => {
            let web = read_numbers(&data_dir).map_err(|e| anyhow::anyhow!("{}: {e}", data_dir.display()))?;
            let ladder_dir = (!ladder_dir.as_os_str().is_empty()).then_some(ladder_dir.as_path());
            let report = poz2_web::stats::Report::new(&web, ladder_dir, unix_now());
            println!("{}", serde_json::to_string_pretty(&report)?);
            Ok(())
        }
        Cmd::Delete { id, data_dir } => {
            if open(&data_dir)?.delete(&id)? {
                println!("deleted {id}");
                Ok(())
            } else {
                bail!("no report {id}")
            }
        }
    }
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("poz2-web: {e:#}");
            ExitCode::FAILURE
        }
    }
}
