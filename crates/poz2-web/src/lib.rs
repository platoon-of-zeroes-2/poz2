//! `poz2-web`: the POZ2 website: the project homepage, the bug desk, the leaderboards and
//! the encyclopedia.
//!
//! The bug desk is an open form (no login) where players report bugs with screenshots and logs,
//! and CLI subcommands (`list`, `show`, `update`, `delete`) that agents run over SSH to triage.
//! Reports live on disk, one folder per report: `<data-dir>/RPT-0001/report.json` plus
//! `attachments/`. They are private: over HTTP a report only goes in, and nothing reads,
//! changes or deletes one. What the desk shows in public is the project's GitHub issues
//! ([`github`]).
//!
//! Milestone 67 adds token-gated client release downloads ([`update`]): off unless
//! `serve` gets `--releases-dir` and `--update-token-file`, and answering the plain 404 of
//! an unknown path to any request without the right token.
//!
//! With `serve --ladder-dir` it also shows a `poz2-server`'s automatch leaderboards and match
//! history ([`ladder`]), and lets players link their key to a Steam account ([`steam`],
//! [`identity`]).
//!
//! The encyclopedia ([`encyclopedia`]) shows every unit's figures, compares two of them and lets
//! them fight, all of it worked out by `poz2-sim`.
//!
//! It counts downloads and update checks, nothing about who made them ([`metrics`]). The
//! maintainers read those and the server's numbers at `/admin/stats`, with the update token, or
//! with `poz2-web stats` ([`stats`]).

pub mod encyclopedia;
pub mod github;
pub mod http;
mod https;
pub mod identity;
pub mod ladder;
pub mod metrics;
pub mod ratelimit;
pub mod stats;
pub mod steam;
pub mod store;
pub mod time;
pub mod update;
pub mod validate;

pub use http::{AppConfig, LinkConfig, router, router_with_updates, site};
pub use ladder::Ladder;
pub use metrics::WebMetrics;
pub use ratelimit::Limits;
pub use update::UpdateConfig;
pub use store::{Attachment, NewReport, Report, Status, Store};
