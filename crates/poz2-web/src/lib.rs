//! `poz2-web`: the POZ2 website: the project homepage, the bug desk and the leaderboards.
//!
//! The bug desk is an open form (no login) where friends report bugs with screenshots and logs, a public
//! board of recent reports, and CLI subcommands (`list`, `show`, `update`, `delete`) that
//! agents run over SSH to triage. Reports live on disk, one folder per report:
//! `<data-dir>/RPT-0001/report.json` plus `attachments/`. The HTTP side has no admin,
//! update or delete endpoint; triage happens only through the CLI on the host.
//!
//! Milestone 67 adds token-gated client release downloads ([`update`]): off unless
//! `serve` gets `--releases-dir` and `--update-token-file`, and answering the plain 404 of
//! an unknown path to any request without the right token.
//!
//! With `serve --ladder-dir` it also shows a `poz2-server`'s automatch leaderboards and match
//! history ([`ladder`]), and lets players link their key to a Steam account ([`steam`],
//! [`identity`]).

pub mod http;
pub mod identity;
pub mod ladder;
pub mod ratelimit;
pub mod steam;
pub mod store;
pub mod time;
pub mod update;
pub mod validate;

pub use http::{AppConfig, LinkConfig, router, router_with_updates, site};
pub use ladder::Ladder;
pub use ratelimit::Limits;
pub use update::UpdateConfig;
pub use store::{Attachment, NewReport, Report, Status, Store};
