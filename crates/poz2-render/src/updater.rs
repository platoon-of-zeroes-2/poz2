//! Milestone 67: the launch auto-updater. Milestone 76 (BUG-431): signed releases, a
//! GitHub Releases source and the signed lobby-host offer.
//!
//! Friends' bundles carry an `update.json` beside the game (or in the data folder; the
//! pre-rebrand `opencoh2` data folder is read too):
//!
//! ```json
//! { "url": "https://updates.example.net", "token": "…" }
//! ```
//!
//! Every key is optional:
//!
//! | Key | Meaning |
//! | --- | --- |
//! | `url` + `token` | the **primary** source: a token-gated `poz2-web` (both or neither) |
//! | `github_repo` | `owner/name` of the **secondary** source, GitHub Releases (default: the repository baked at build time) |
//! | `bug_report_url` | where Report Bug goes (else the primary `url`, else GitHub Issues) |
//! | `allow_unsigned` | accept unsigned custom builds (still SHA-256 checked); off by default |
//!
//! **Primary** (`url` + `token`, kept exactly as Milestone 67 shipped it so existing
//! friends keep updating): the client asks `<url>/api/update/manifest` (header
//! `X-OpenCoH2-Update-Token`, the name the deployed server checks). When this build has a
//! release key and the server also serves `<url>/api/update/signature`, the manifest's
//! Ed25519 signature must verify; a server without signatures is trusted as before through
//! HTTPS and its secret token.
//!
//! **The project's site** (PT-10; used when `update.json` names no primary): the public
//! `<origin>/download/manifest.json` and `manifest.json.sig` of the web origin baked into this
//! build ([`poz2_version::baked_web_origin`]). The signature is checked over the raw bytes
//! before a field is read. While a release is being published the site can serve files of two
//! releases, so one that does not check out is "try again later" and never installed.
//!
//! **Secondary** (GitHub Releases, used when neither of those can be reached):
//! the latest release's `manifest.json` and `manifest.json.sig` assets. The signature must
//! verify against the release key baked into this build (`POZ2_RELEASE_PUBKEY`); a build
//! without one never installs from the site or from GitHub unless `allow_unsigned` is set.
//! As a fallback GitHub only counts when it has a newer *version*: two sources with two builds
//! of one version would otherwise replace each other's for ever.
//!
//! Either way, a manifest naming another build than this one downloads the platform's
//! file into `poz2-client[.exe].new` beside the program, hashing it on the way; only a
//! file whose size and SHA-256 match the manifest is swapped in. A banner in the menu tells
//! how far it is; with its `RESTART TO APPLY` the game starts again with the same arguments.
//! `server.json`, `update.json` and the data folder's
//! `options.json`, `keybinds.json` and `profiles.json` are never touched. After a signed
//! install the manifest and its signature are kept in the data folder's `release/`, so
//! this player can offer the same signed release when hosting a LAN lobby.
//!
//! - No source (no `update.json` and no release key), `--no-update`, `--capture-suite`,
//!   `--fps-bench` or a test build: no check at all, no delay.
//! - Offline or a slow server: the check gives up after [`CHECK_TIMEOUT`] and the game
//!   goes on without a word (a check started from the lobby says what went wrong).
//! - Linux swaps by `rename(new, exe)`. Windows cannot replace a running `.exe` but can
//!   rename it, so it renames `exe -> exe.old`, then `new -> exe`; the next start deletes
//!   `exe.old` (and keeps trying while the old program is still closing).
//! - The token is never logged or shown.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bevy::ecs::query::QueryFilter;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::lobby::widgets::{button, row, text};
use crate::lobby::{GO, GO_EDGE, MUTED, PAPER, ROW_BG, STEEL_EDGE, set_display};
use crate::ui_button::Interaction;
use crate::ui_theme::{DarkGround, Face, Ink, Skin, ThemeRoot, ThemedButton};

/// The config file's name, beside the program or in the data folder.
pub const UPDATE_JSON: &str = "update.json";

/// Request header carrying the token. The pre-rebrand name on purpose: the deployed
/// update server checks exactly this header.
pub const TOKEN_HEADER: &str = "X-OpenCoH2-Update-Token";

/// Connect and manifest budget: offline play never waits longer than this.
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(4);

/// Longest a download may take before it is abandoned.
const DOWNLOAD_BUDGET: Duration = Duration::from_secs(20 * 60);

/// Largest manifest read, in bytes.
const MAX_MANIFEST_BYTES: u64 = 64 * 1024;

/// Largest signature file read, in bytes.
const MAX_SIG_BYTES: u64 = 1024;

/// Largest GitHub release description read, in bytes.
const MAX_RELEASE_JSON_BYTES: u64 = 1024 * 1024;

/// Largest client build accepted, in bytes.
const MAX_BUILD_BYTES: u64 = 1024 * 1024 * 1024;

/// GitHub's REST API.
pub const GITHUB_API: &str = "https://api.github.com";

// ---------------------------------------------------------------------------------------
// update.json
// ---------------------------------------------------------------------------------------

/// The primary source: a token-gated update server.
#[derive(Clone, PartialEq, Eq)]
pub struct TokenServer {
    pub url: String,
    pub token: String,
}

impl std::fmt::Debug for TokenServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenServer")
            .field("url", &self.url)
            .field("token", &"<redacted>")
            .finish()
    }
}

impl TokenServer {
    pub fn manifest_url(&self) -> String {
        format!("{}/api/update/manifest", self.url)
    }

    pub fn signature_url(&self) -> String {
        format!("{}/api/update/signature", self.url)
    }

    pub fn download_url(&self, platform: &str) -> String {
        format!("{}/api/update/download/{platform}", self.url)
    }
}

/// `update.json`, parsed and checked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateConfig {
    /// `url` + `token`: the primary source.
    pub server: Option<TokenServer>,
    /// `github_repo`: the secondary source's repository (else the baked default).
    pub github_repo: Option<String>,
    /// `bug_report_url`: where Report Bug goes.
    pub bug_report_url: Option<String>,
    /// `allow_unsigned`: accept unsigned custom builds (SHA-256 still checked).
    pub allow_unsigned: bool,
}

#[derive(Deserialize)]
struct RawUpdateJson {
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    github_repo: Option<String>,
    #[serde(default)]
    bug_report_url: Option<String>,
    #[serde(default, alias = "allow_unsigned_custom_builds")]
    allow_unsigned: bool,
}

impl UpdateConfig {
    /// Parse and check `update.json`. Errors never contain the token.
    pub fn parse(text: &str) -> Result<UpdateConfig, String> {
        let raw: RawUpdateJson = serde_json::from_str(text)
            .map_err(|e| format!("not valid update.json ({})", redact_serde_error(&e)))?;
        let blank = |v: &Option<String>| v.as_deref().map(str::trim).is_none_or(str::is_empty);
        let server = match (blank(&raw.url), blank(&raw.token)) {
            (true, true) => None,
            (false, true) => return Err("\"token\" is empty or not printable ASCII".to_string()),
            (true, false) => return Err("\"token\" is set but \"url\" is missing".to_string()),
            (false, false) => {
                let url = raw.url.unwrap_or_default().trim().trim_end_matches('/').to_string();
                let token = raw.token.unwrap_or_default().trim().to_string();
                if !is_allowed_url(&url) {
                    return Err(format!("\"url\" must be an https:// address (got {url:?})"));
                }
                if token.chars().any(|c| !c.is_ascii_graphic()) {
                    return Err("\"token\" is empty or not printable ASCII".to_string());
                }
                Some(TokenServer { url, token })
            }
        };
        let github_repo = match raw.github_repo.map(|r| r.trim().to_string()).filter(|r| !r.is_empty()) {
            Some(repo) if poz2_version::is_valid_github_repo(&repo) => Some(repo),
            Some(repo) => return Err(format!("\"github_repo\" must be owner/name (got {repo:?})")),
            None => None,
        };
        let bug_report_url = match raw.bug_report_url.map(|u| u.trim().to_string()).filter(|u| !u.is_empty()) {
            Some(url) if is_allowed_url(url.trim_end_matches('/')) => Some(url),
            Some(url) => return Err(format!("\"bug_report_url\" must be an https:// address (got {url:?})")),
            None => None,
        };
        Ok(UpdateConfig {
            server,
            github_repo,
            bug_report_url,
            allow_unsigned: raw.allow_unsigned,
        })
    }

    /// The primary server's address (for log lines).
    pub fn url(&self) -> Option<&str> {
        self.server.as_ref().map(|s| s.url.as_str())
    }

    /// The GitHub repository of the secondary source.
    pub fn repo(&self) -> &str {
        self.github_repo.as_deref().unwrap_or_else(|| poz2_version::github_repo())
    }

    /// Where Report Bug goes when this config says so: `bug_report_url`, else the
    /// primary server's own bug-report page (the friends' private portal), else `None`.
    pub fn bug_report_site(&self) -> Option<String> {
        if let Some(url) = &self.bug_report_url {
            return Some(url.clone());
        }
        self.server.as_ref().map(|s| format!("{}/", s.url))
    }

    /// `https://host[:port]` of the community site: the primary server's, else the bug-report
    /// portal's.
    pub fn web_origin(&self) -> Option<String> {
        let site = self.url().map(str::to_string).or_else(|| self.bug_report_site())?;
        let (scheme, rest) = site.split_once("://")?;
        let host = rest.split(['/', '?', '#']).next().filter(|host| !host.is_empty())?;
        Some(format!("{scheme}://{host}"))
    }
}

/// A serde error without the input around it (which could hold the token).
fn redact_serde_error(e: &serde_json::Error) -> String {
    format!("{:?} at line {} column {}", e.classify(), e.line(), e.column())
}

/// `https://` anywhere; plain `http://` only to this machine (local testing).
fn is_allowed_url(url: &str) -> bool {
    let host_of = |rest: &str| rest.split(['/', ':']).next().unwrap_or("").to_string();
    if let Some(rest) = url.strip_prefix("https://") {
        return !host_of(rest).is_empty();
    }
    if let Some(rest) = url.strip_prefix("http://") {
        return matches!(host_of(rest).as_str(), "127.0.0.1" | "localhost");
    }
    false
}

/// Find `update.json`: beside the program first, then in the data folder(s). `None` when
/// none has one.
pub fn find_update_json(
    exe_dir: Option<&Path>,
    data_dirs: &[&Path],
) -> Option<(PathBuf, Result<UpdateConfig, String>)> {
    exe_dir
        .into_iter()
        .chain(data_dirs.iter().copied())
        .map(|dir| dir.join(UPDATE_JSON))
        .find(|p| p.is_file())
        .map(|path| {
            let parsed = std::fs::read_to_string(&path)
                .map_err(|e| format!("cannot read it ({e})"))
                .and_then(|text| UpdateConfig::parse(&text));
            (path, parsed)
        })
}

/// The running program's `update.json`: beside it, then in the `poz2` data folder, then in
/// the pre-rebrand `opencoh2` one.
pub fn find_live_update_json() -> Option<(PathBuf, Result<UpdateConfig, String>)> {
    let exe_dir = poz2_vfs::paths::exe_dir();
    let data = poz2_vfs::poz2_data_dir();
    let legacy = poz2_vfs::legacy_data_dir();
    let dirs: Vec<&Path> = [data.as_deref(), legacy.as_deref()].into_iter().flatten().collect();
    find_update_json(exe_dir.as_deref(), &dirs)
}

// ---------------------------------------------------------------------------------------
// Sources
// ---------------------------------------------------------------------------------------

/// Where a check looks, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// The token-gated update server (primary).
    Server(TokenServer),
    /// The project's public site, `https://host` (no token; signed releases).
    Web { origin: String },
    /// GitHub Releases of `repo` (secondary).
    GitHub { repo: String },
    /// A LAN host's signed release offer (lobby version sync).
    HostOffer(poz2_net::HostReleaseOffer),
}

/// How a check verifies what it installs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrustPolicy {
    /// The release public key, `None` in a development build.
    pub public_key: Option<[u8; 32]>,
    /// The player opted in to unsigned custom builds.
    pub allow_unsigned: bool,
}

impl TrustPolicy {
    /// This build's key and `update.json`'s opt-in.
    pub fn for_config(cfg: Option<&UpdateConfig>) -> TrustPolicy {
        TrustPolicy {
            public_key: poz2_version::release::baked_public_key(),
            allow_unsigned: cfg.is_some_and(|c| c.allow_unsigned),
        }
    }

    /// Check `manifest`'s detached signature `sig` (`None`: there is none).
    pub fn check_manifest(&self, manifest: &[u8], sig: Option<&str>) -> Result<Trust, String> {
        let result = match (self.public_key, sig) {
            (Some(key), Some(sig)) => poz2_version::release::verify_bytes(&key, manifest, sig),
            (Some(_), None) => Err(poz2_version::release::VerifyError::MalformedSignature),
            (None, _) => Err(poz2_version::release::VerifyError::NoPublicKey),
        };
        match result {
            Ok(()) => Ok(Trust::Signed),
            Err(_) if self.allow_unsigned => Ok(Trust::Unsigned),
            Err(poz2_version::release::VerifyError::NoPublicKey) => Err(
                "this build has no release key (development build), so it installs no unsigned release; set \"allow_unsigned\": true in update.json to accept custom builds"
                    .to_string(),
            ),
            Err(poz2_version::release::VerifyError::MalformedSignature) if sig.is_none() => Err(
                "the release is not signed; refusing it (set \"allow_unsigned\": true in update.json to accept custom builds)"
                    .to_string(),
            ),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// Whether an installed release was signed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trust {
    Signed,
    Unsigned,
}

/// The sources a launch or lobby check tries, in order: the primary server when
/// `update.json` names one, else the project's site; then GitHub Releases. The public ones
/// only when this build can verify them (a baked release key) or the player accepts unsigned
/// builds.
pub fn sources_for(cfg: Option<&UpdateConfig>, policy: &TrustPolicy) -> Vec<Source> {
    let mut out = Vec::new();
    let public = policy.public_key.is_some() || policy.allow_unsigned;
    if let Some(server) = cfg.and_then(|c| c.server.clone()) {
        out.push(Source::Server(server));
    } else if let Some(origin) = poz2_version::baked_web_origin().filter(|o| public && is_allowed_url(o)) {
        out.push(Source::Web { origin: origin.trim_end_matches('/').to_string() });
    }
    if public {
        let repo = cfg.map_or_else(|| poz2_version::github_repo().to_string(), |c| c.repo().to_string());
        out.push(Source::GitHub { repo });
    }
    out
}

/// `https://api.github.com/repos/<repo>/releases/latest`.
pub fn github_latest_release_url(repo: &str) -> String {
    format!("{GITHUB_API}/repos/{repo}/releases/latest")
}

/// The parts of a GitHub release the updater reads.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct GitHubRelease {
    #[serde(default)]
    pub tag_name: String,
    #[serde(default)]
    pub assets: Vec<GitHubAsset>,
}

/// One file attached to a GitHub release.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct GitHubAsset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
}

impl GitHubRelease {
    pub fn parse(bytes: &[u8]) -> Result<GitHubRelease, String> {
        serde_json::from_slice(bytes).map_err(|e| format!("bad GitHub release description ({e})"))
    }

    /// The download address of the asset called `name` (https only).
    pub fn asset_url(&self, name: &str) -> Option<&str> {
        self.assets
            .iter()
            .find(|a| a.name == name)
            .map(|a| a.browser_download_url.as_str())
            .filter(|u| u.starts_with("https://"))
    }
}

// ---------------------------------------------------------------------------------------
// Manifest and build comparison
// ---------------------------------------------------------------------------------------

/// `manifest.json` from `scripts/publish-release.sh`.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Manifest {
    pub version: String,
    pub commit: String,
    /// The source stamp of the build ([`poz2_version::POZ2_TREE_STAMP`]), when published.
    #[serde(default)]
    pub tree_stamp: Option<String>,
    #[serde(default)]
    pub platforms: BTreeMap<String, ReleaseFile>,
}

/// One platform's build in the manifest.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct ReleaseFile {
    pub file: String,
    pub size: u64,
    pub sha256: String,
    /// Milestone 76: where the file can be downloaded without a token (GitHub release
    /// manifests carry it; the lobby-host offer downloads from here).
    #[serde(default)]
    pub url: Option<String>,
}

impl Manifest {
    pub fn parse(bytes: &[u8]) -> Result<Manifest, String> {
        let m: Manifest =
            serde_json::from_slice(bytes).map_err(|e| format!("bad update manifest ({e})"))?;
        if parse_version(&m.version).is_none() {
            return Err(format!("bad update manifest version {:?}", m.version));
        }
        Ok(m)
    }

    /// This platform's build, checked: a 64-digit hex SHA-256 and a sane size.
    pub fn release_for(&self, platform: &str) -> Result<&ReleaseFile, String> {
        let r = self
            .platforms
            .get(platform)
            .ok_or_else(|| format!("the update server has no {platform} build"))?;
        if r.sha256.len() != 64 || !r.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("the {platform} build has a malformed SHA-256"));
        }
        if r.size == 0 || r.size > MAX_BUILD_BYTES {
            return Err(format!("the {platform} build has a bad size ({})", r.size));
        }
        Ok(r)
    }

    /// `v0.67.0 (abc1234)`.
    pub fn label(&self) -> String {
        format!("v{} ({})", self.version, self.commit)
    }

    /// The build as a client of it announces itself: `0.67.0+abc1234[.t0123456789ab]`.
    pub fn wire(&self) -> String {
        let stamp = self.tree_stamp.as_deref().map(|t| format!(".t{t}")).unwrap_or_default();
        format!("{}+{}{stamp}", self.version.trim().trim_start_matches('v'), self.commit.trim().to_ascii_lowercase())
    }
}

/// The manifest key of this platform, or `None` where no build is published.
pub fn platform_key() -> Option<&'static str> {
    if cfg!(windows) {
        Some("windows")
    } else if cfg!(target_os = "linux") {
        Some("linux")
    } else {
        None
    }
}

/// `0.66.0` -> `(0, 66, 0)`.
pub fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    poz2_version::parse_version(v)
}

/// What the manifest's build means for this one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Same build: nothing to do.
    UpToDate,
    /// Another build to install: newer, or the same version from another commit.
    Update,
    /// This build is newer than the published one (a developer build): keep it.
    LocalNewer,
}

/// Compare the published build with this one, both as announced in a lobby
/// ([`poz2_version::wire_version`]). Only a build that could not play with this one updates
/// ([`poz2_version::builds_match`]), and never a downgrade. A same-version build with an
/// unknown commit on either side is the same build, so a development build never loops.
pub fn compare_builds(published: &str, this: &str) -> Verdict {
    if poz2_version::builds_match(published, this) {
        return Verdict::UpToDate;
    }
    let version = |wire: &str| parse_version(poz2_version::split_wire(wire).0);
    let (Some(theirs), Some(ours)) = (version(published), version(this)) else {
        return Verdict::UpToDate;
    };
    if theirs > ours {
        return Verdict::Update;
    }
    if theirs < ours { Verdict::LocalNewer } else { Verdict::Update }
}

// ---------------------------------------------------------------------------------------
// Download, verify, swap
// ---------------------------------------------------------------------------------------

/// Lower-case hex SHA-256 of a file.
pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Download progress the overlay reads.
#[derive(Debug, Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub cancel: AtomicBool,
}

/// Why a download did not produce a verified file.
#[derive(Debug, PartialEq, Eq)]
pub enum DownloadError {
    Cancelled,
    WrongSize { expected: u64, got: u64 },
    ChecksumMismatch,
    Io(String),
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DownloadError::Cancelled => write!(f, "cancelled"),
            DownloadError::WrongSize { expected, got } => {
                write!(f, "download was {got} bytes, expected {expected}")
            }
            DownloadError::ChecksumMismatch => {
                write!(f, "the download is damaged (SHA-256 does not match); nothing was changed")
            }
            DownloadError::Io(e) => write!(f, "{e}"),
        }
    }
}

/// Stream `reader` into `dest` (created fresh), hashing as it goes. Anything but exactly
/// `expected_size` bytes with SHA-256 `expected_sha256` deletes `dest` and fails.
pub fn download_verified(
    reader: &mut dyn Read,
    dest: &Path,
    expected_size: u64,
    expected_sha256: &str,
    progress: &Progress,
) -> Result<(), DownloadError> {
    let result = (|| {
        let mut out = File::create(dest).map_err(|e| {
            DownloadError::Io(format!("cannot write {} ({e})", dest.display()))
        })?;
        progress.total.store(expected_size, Ordering::Relaxed);
        progress.done.store(0, Ordering::Relaxed);
        let mut h = Sha256::new();
        let mut buf = vec![0u8; 64 * 1024];
        let mut got: u64 = 0;
        loop {
            if progress.cancel.load(Ordering::Relaxed) {
                return Err(DownloadError::Cancelled);
            }
            let n = reader
                .read(&mut buf)
                .map_err(|e| DownloadError::Io(format!("download failed ({e})")))?;
            if n == 0 {
                break;
            }
            got += n as u64;
            if got > expected_size {
                return Err(DownloadError::WrongSize {
                    expected: expected_size,
                    got,
                });
            }
            h.update(&buf[..n]);
            out.write_all(&buf[..n])
                .map_err(|e| DownloadError::Io(format!("cannot write {} ({e})", dest.display())))?;
            progress.done.store(got, Ordering::Relaxed);
        }
        out.flush()
            .and_then(|()| out.sync_all())
            .map_err(|e| DownloadError::Io(format!("cannot write {} ({e})", dest.display())))?;
        if got != expected_size {
            return Err(DownloadError::WrongSize {
                expected: expected_size,
                got,
            });
        }
        if !hex(&h.finalize()).eq_ignore_ascii_case(expected_sha256.trim()) {
            return Err(DownloadError::ChecksumMismatch);
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(dest);
    }
    result
}

/// `poz2-client[.exe]` -> `poz2-client[.exe].new`.
pub fn staged_path(exe: &Path) -> PathBuf {
    sibling_with_suffix(exe, ".new")
}

/// `poz2-client[.exe]` -> `poz2-client[.exe].old` (Windows swap leftover).
pub fn old_path(exe: &Path) -> PathBuf {
    sibling_with_suffix(exe, ".old")
}

fn sibling_with_suffix(exe: &Path, suffix: &str) -> PathBuf {
    let mut name = exe.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(suffix);
    exe.with_file_name(name)
}

/// The files beside `exe` a previous update left: `<exe>.old`, `<exe>.old2` and so on
/// ([`free_old_path`]) and a stale `<exe>.new` that never got verified.
fn leftovers(exe: &Path) -> Vec<PathBuf> {
    let (old, new) = (old_path(exe), staged_path(exe));
    let extra = (2..=MAX_OLD).map(|n| sibling_with_suffix(exe, &format!(".old{n}")));
    [old, new].into_iter().chain(extra).filter(|p| p.is_file()).collect()
}

/// How many replaced programs may wait beside the game for the last player to close them.
const MAX_OLD: u32 = 9;

/// Where the replaced program goes: `<exe>.old`, or the next free name while another copy of
/// the game still runs from that one.
#[cfg_attr(unix, allow(dead_code))]
fn free_old_path(exe: &Path) -> PathBuf {
    let names = (2..=MAX_OLD).map(|n| sibling_with_suffix(exe, &format!(".old{n}")));
    std::iter::once(old_path(exe))
        .chain(names)
        .find(|p| !p.exists() || std::fs::remove_file(p).is_ok())
        .unwrap_or_else(|| old_path(exe))
}

/// How long the replaced program gets to close before its file is left for the next start.
const CLEANUP_PATIENCE: Duration = Duration::from_secs(60);

/// Remove a previous update's leftovers beside the program. Windows cannot delete a program
/// that is still closing, which right after an update it is: those are tried again in the
/// background for a minute, and at the next start.
pub fn cleanup_leftovers(exe: &Path) {
    let sweep = |exe: &Path| -> Vec<(PathBuf, io::Error)> {
        let gone = |p: PathBuf| match std::fs::remove_file(&p) {
            Ok(()) => {
                crate::startup::log_line(&format!("Updater: removed {}", p.display()));
                None
            }
            Err(e) => Some((p, e)),
        };
        leftovers(exe).into_iter().filter_map(gone).collect()
    };
    if sweep(exe).is_empty() {
        return;
    }
    let olds: Vec<PathBuf> = leftovers(exe).into_iter().filter(|p| *p != staged_path(exe)).collect();
    let _ = std::thread::Builder::new().name("poz2-update-cleanup".into()).spawn(move || {
        let start = std::time::Instant::now();
        let mut left = olds;
        while !left.is_empty() && start.elapsed() < CLEANUP_PATIENCE {
            std::thread::sleep(Duration::from_secs(1));
            left.retain(|p| p.exists() && std::fs::remove_file(p).is_err());
        }
        for p in left {
            crate::startup::log_line(&format!("Updater: {} is still in use; the next start removes it", p.display()));
        }
    });
}

/// Swap the verified `new` file in as `exe`.
///
/// - Unix: mark `new` executable (0755) and `rename(new, exe)`, atomic on one filesystem.
/// - Windows: `rename(exe, exe.old)` (allowed for a running program), then
///   `rename(new, exe)`; when the second step fails the first is undone.
///
/// Whatever fails, `new` does not stay behind.
pub fn swap_in(exe: &Path, new: &Path) -> io::Result<()> {
    #[cfg(unix)]
    let swap = || {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(new, std::fs::Permissions::from_mode(0o755))?;
        std::fs::rename(new, exe)
    };
    #[cfg(not(unix))]
    let swap = || {
        let old = free_old_path(exe);
        std::fs::rename(exe, &old)?;
        if let Err(e) = std::fs::rename(new, exe) {
            let _ = std::fs::rename(&old, exe);
            return Err(e);
        }
        Ok(())
    };
    let swapped = swap();
    if swapped.is_err() {
        let _ = std::fs::remove_file(new);
    }
    swapped
}

/// Another copy of the game started from the same folder clears away the staged file, or writes its
/// own there. That one is not ours to install, nor to delete.
fn unchanged(staged: &Path, sha256: &str) -> io::Result<()> {
    if sha256_file(staged)?.eq_ignore_ascii_case(sha256) {
        return Ok(());
    }
    Err(io::Error::other("the download was replaced on the disk"))
}

/// Start `exe` again with this process's own arguments (`--menu`, `--server`, ...).
pub fn relaunch(exe: &Path) -> io::Result<()> {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    std::process::Command::new(exe)
        .args(args)
        .spawn()
        .map(|_| ())
}

// ---------------------------------------------------------------------------------------
// The background job
// ---------------------------------------------------------------------------------------

/// Where an update job is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    Checking,
    /// Nothing to do (`detail` says why, for a check started from the lobby).
    NoUpdate { detail: String },
    /// The source could not be asked or answered oddly (the next source is tried).
    Unreachable { detail: String },
    Downloading { label: String },
    /// Verified and staged at `staged`; the main thread swaps and restarts. `keep` is the
    /// signed manifest to save once the swap succeeded. The build may lie there for hours, so its
    /// `sha256` is compared again before the swap.
    Ready {
        label: String,
        staged: PathBuf,
        sha256: String,
        keep: Option<InstalledRelease>,
    },
    Failed { detail: String },
    Cancelled,
}

/// A signed release's manifest and signature, kept in the data folder after install so
/// this player can offer it when hosting ([`poz2_net::release_sync`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledRelease {
    pub manifest: String,
    pub signature: String,
}

impl InstalledRelease {
    /// Write `release/manifest.json` and `release/manifest.json.sig` under `data_dir`.
    pub fn save(&self, data_dir: &Path) -> io::Result<()> {
        let dir = data_dir.join(poz2_net::release_sync::INSTALLED_RELEASE_DIR);
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join(poz2_net::release_sync::MANIFEST_NAME), &self.manifest)?;
        std::fs::write(
            dir.join(poz2_net::release_sync::MANIFEST_SIG_NAME),
            format!("{}\n", self.signature.trim()),
        )
    }
}

/// One running or finished check.
#[derive(Debug)]
pub struct UpdateJob {
    pub phase: Mutex<Phase>,
    pub progress: Progress,
}

impl UpdateJob {
    fn new() -> UpdateJob {
        UpdateJob {
            phase: Mutex::new(Phase::Checking),
            progress: Progress::default(),
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase.lock().map(|p| p.clone()).unwrap_or(Phase::Failed {
            detail: "updater state lost".to_string(),
        })
    }

    fn set(&self, phase: Phase) {
        if let Ok(mut p) = self.phase.lock() {
            *p = phase;
        }
    }
}

/// Graviola's TLS needs these x86-64 features (CPUs since about 2014).
fn tls_cpu_supported() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("aes")
            && std::arch::is_x86_feature_detected!("ssse3")
            && std::arch::is_x86_feature_detected!("avx")
            && std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("adx")
            && std::arch::is_x86_feature_detected!("bmi2")
            && std::arch::is_x86_feature_detected!("pclmulqdq")
    }
    #[cfg(target_arch = "aarch64")]
    {
        std::arch::is_aarch64_feature_detected!("aes")
            && std::arch::is_aarch64_feature_detected!("sha2")
            && std::arch::is_aarch64_feature_detected!("pmull")
            && std::arch::is_aarch64_feature_detected!("neon")
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        false
    }
}

/// What the server counts versions by: `poz2-client/0.97.0+abc1234 (linux)`.
fn user_agent() -> String {
    format!("poz2-client/{} ({})", poz2_version::wire_version(), std::env::consts::OS)
}

fn agent(global: Option<Duration>) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .root_certs(ureq::tls::RootCerts::WebPki)
        .unversioned_rustls_crypto_provider(Arc::new(rustls_graviola::default_provider()))
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_connect(Some(CHECK_TIMEOUT))
        .timeout_resolve(Some(CHECK_TIMEOUT))
        .timeout_recv_response(Some(CHECK_TIMEOUT))
        .timeout_global(global)
        .user_agent(user_agent())
        .build()
        .new_agent()
}

/// Start a check (and, when there is a newer build, a download) in a background thread.
pub fn spawn_job(sources: Vec<Source>, policy: TrustPolicy, exe: PathBuf) -> Arc<UpdateJob> {
    let job = Arc::new(UpdateJob::new());
    let worker = job.clone();
    let spawned = std::thread::Builder::new()
        .name("poz2-updater".to_string())
        .spawn(move || {
            let phase = run_job(&sources, &policy, &exe, &worker);
            log_phase(&phase);
            worker.set(phase);
        });
    if let Err(e) = spawned {
        job.set(Phase::Unreachable {
            detail: format!("could not start the update check ({e})"),
        });
    }
    job
}

fn log_phase(phase: &Phase) {
    let line = match phase {
        Phase::NoUpdate { detail } => format!("Updater: no update ({detail})"),
        Phase::Unreachable { detail } => format!("Updater: skipped ({detail})"),
        Phase::Ready { label, staged, keep, .. } => format!(
            "Updater: {label} verified at {}{}",
            staged.display(),
            if keep.is_some() { " (Ed25519 signature verified)" } else { "" }
        ),
        Phase::Failed { detail } => format!("Updater: failed ({detail})"),
        Phase::Cancelled => "Updater: download skipped by the player".to_string(),
        Phase::Checking | Phase::Downloading { .. } => return,
    };
    crate::startup::log_line(&line);
}

/// One GET's outcome.
enum Fetch {
    Body(Vec<u8>),
    NotFound,
    Failed(String),
}

/// GET `url` as UTF-8 text (at most `limit` bytes): the community server directory.
pub fn fetch_text(url: &str, limit: u64) -> Result<String, String> {
    if !tls_cpu_supported() && url.starts_with("https://") {
        return Err("this CPU lacks the AES/AVX2 features HTTPS needs".to_string());
    }
    match fetch(url, None, limit, Some("application/json")) {
        Fetch::Body(bytes) => String::from_utf8(bytes).map_err(|_| format!("{url} is not UTF-8 text")),
        Fetch::NotFound => Err(format!("{url} was not found (404)")),
        Fetch::Failed(err) => Err(err),
    }
}

/// GET `url` (with the update token when given), reading at most `limit` bytes.
fn fetch(url: &str, token: Option<&str>, limit: u64, accept: Option<&str>) -> Fetch {
    let mut req = agent(Some(CHECK_TIMEOUT)).get(url);
    if let Some(token) = token {
        req = req.header(TOKEN_HEADER, token);
    }
    if let Some(accept) = accept {
        req = req.header("Accept", accept);
    }
    match req.call() {
        Ok(mut res) => match res.body_mut().with_config().limit(limit).read_to_vec() {
            Ok(bytes) => Fetch::Body(bytes),
            Err(e) => Fetch::Failed(format!("reading {url} failed ({e})")),
        },
        Err(ureq::Error::StatusCode(404)) => Fetch::NotFound,
        Err(e) => Fetch::Failed(format!("{e}")),
    }
}

fn run_job(sources: &[Source], policy: &TrustPolicy, exe: &Path, job: &UpdateJob) -> Phase {
    let Some(platform) = platform_key() else {
        return Phase::NoUpdate {
            detail: "no published builds for this system".to_string(),
        };
    };
    if sources.is_empty() {
        return Phase::NoUpdate {
            detail: "no update source (no update.json and no release key in this build)".to_string(),
        };
    }
    if !tls_cpu_supported() {
        return Phase::Unreachable {
            detail: "this CPU lacks the AES/AVX2 features the updater's HTTPS needs".to_string(),
        };
    }
    let mut skipped = Vec::new();
    for (i, source) in sources.iter().enumerate() {
        job.set(Phase::Checking);
        let phase = match source {
            Source::Server(server) => run_server(server, policy, platform, exe, job),
            Source::Web { origin } => run_web(origin, policy, platform, exe, job),
            Source::GitHub { repo } => run_github(repo, policy, platform, exe, job, i > 0),
            Source::HostOffer(offer) => run_host_offer(offer, policy, platform, exe, job),
        };
        match phase {
            Phase::Unreachable { detail } => skipped.push(detail),
            other => return other,
        }
    }
    Phase::Unreachable {
        detail: skipped.join("; "),
    }
}

/// The verdict for `manifest` and this binary: the platform's build to install, or the
/// phase that ends the job.
pub fn plan_install(manifest: &Manifest, platform: &str, exe: &Path) -> Result<ReleaseFile, Phase> {
    let ours = poz2_version::build_version_label();
    match compare_builds(&manifest.wire(), &poz2_version::wire_version()) {
        Verdict::UpToDate => {
            return Err(Phase::NoUpdate {
                detail: format!("{ours} is the newest build"),
            });
        }
        Verdict::LocalNewer => {
            return Err(Phase::NoUpdate {
                detail: format!("{ours} is newer than the published {}", manifest.label()),
            });
        }
        Verdict::Update => {}
    }
    let release = manifest
        .release_for(platform)
        .map_err(|detail| Phase::Unreachable { detail })?
        .clone();
    // Never loop: if this very program already is the published file, stop here.
    if let Ok(sha) = sha256_file(exe)
        && sha.eq_ignore_ascii_case(&release.sha256)
    {
        return Err(Phase::NoUpdate {
            detail: format!("this program already is the published {}", manifest.label()),
        });
    }
    Ok(release)
}

/// Download `url` into the staged file and check its size and SHA-256 against `release`.
fn download_and_stage(
    url: &str,
    token: Option<&str>,
    release: &ReleaseFile,
    label: String,
    exe: &Path,
    job: &UpdateJob,
    keep: Option<InstalledRelease>,
) -> Phase {
    job.set(Phase::Downloading {
        label: label.clone(),
    });
    job.progress.total.store(release.size, Ordering::Relaxed);
    let staged = staged_path(exe);
    let mut req = agent(Some(DOWNLOAD_BUDGET)).get(url);
    if let Some(token) = token {
        req = req.header(TOKEN_HEADER, token);
    }
    let mut response = match req.call() {
        Ok(r) => r,
        Err(e) => {
            return Phase::Failed {
                detail: format!("could not download {label} ({e})"),
            };
        }
    };
    let mut reader = response
        .body_mut()
        .with_config()
        .limit(release.size + 1)
        .reader();
    match download_verified(&mut reader, &staged, release.size, &release.sha256, &job.progress) {
        Ok(()) => Phase::Ready { label, staged, sha256: release.sha256.clone(), keep },
        Err(DownloadError::Cancelled) => Phase::Cancelled,
        Err(e) => Phase::Failed {
            detail: e.to_string(),
        },
    }
}

/// `<origin>/download/<platform>?v=<version>-<commit>`. The name of the build keeps a cache on
/// the way from handing out the file it kept of the last release.
fn web_download_url(origin: &str, platform: &str, manifest: &Manifest) -> String {
    let clean = |s: &str| s.trim().chars().filter(|c| c.is_ascii_alphanumeric() || ".-_".contains(*c)).collect::<String>();
    format!("{origin}/download/{platform}?v={}-{}", clean(&manifest.version), clean(&manifest.commit))
}

/// PT-10: the project's public site. Whatever does not check out there may be a release on its
/// way up, half of it the old one: nothing is installed, the next source is asked, and the next
/// start tries again.
fn run_web(origin: &str, policy: &TrustPolicy, platform: &str, exe: &Path, job: &UpdateJob) -> Phase {
    let site = origin.split_once("://").map_or(origin, |(_, host)| host);
    let later = |why: String| Phase::Unreachable {
        detail: format!("{site} may be publishing a release right now, try again later ({why})"),
    };
    let away = |why: String| Phase::Unreachable { detail: format!("could not get the release from {site} ({why})") };
    let manifest_url = format!("{origin}/download/{}", poz2_net::release_sync::MANIFEST_NAME);
    let bytes = match fetch(&manifest_url, None, MAX_MANIFEST_BYTES, None) {
        Fetch::Body(b) => b,
        Fetch::NotFound => return away("it has none".into()),
        Fetch::Failed(e) => return away(e),
    };
    let sig_url = format!("{origin}/download/{}", poz2_net::release_sync::MANIFEST_SIG_NAME);
    let sig = match fetch(&sig_url, None, MAX_SIG_BYTES, None) {
        Fetch::Body(b) => Some(String::from_utf8_lossy(&b).trim().to_string()),
        Fetch::NotFound => None,
        Fetch::Failed(e) => return away(e),
    };
    // Verify the bytes as they came, before reading a single field of them.
    let trust = match policy.check_manifest(&bytes, sig.as_deref()) {
        Ok(t) => t,
        Err(why) => return later(why),
    };
    let manifest = match Manifest::parse(&bytes) {
        Ok(m) => m,
        Err(why) => return later(why),
    };
    let release = match plan_install(&manifest, platform, exe) {
        Ok(r) => r,
        Err(phase) => return phase,
    };
    let keep = (trust == Trust::Signed).then(|| InstalledRelease {
        manifest: String::from_utf8_lossy(&bytes).into_owned(),
        signature: sig.unwrap_or_default(),
    });
    let url = web_download_url(origin, platform, &manifest);
    match download_and_stage(&url, None, &release, manifest.label(), exe, job, keep) {
        Phase::Failed { detail } => later(detail),
        phase => phase,
    }
}

/// The primary, token-gated server.
fn run_server(server: &TokenServer, policy: &TrustPolicy, platform: &str, exe: &Path, job: &UpdateJob) -> Phase {
    let bytes = match fetch(&server.manifest_url(), Some(&server.token), MAX_MANIFEST_BYTES, None) {
        Fetch::Body(b) => b,
        Fetch::NotFound => {
            return Phase::Unreachable {
                detail: "the update server did not accept this bundle's token (404)".to_string(),
            };
        }
        Fetch::Failed(e) => {
            return Phase::Unreachable {
                detail: format!("could not reach the update server ({e})"),
            };
        }
    };
    let manifest = match Manifest::parse(&bytes) {
        Ok(m) => m,
        Err(detail) => return Phase::Unreachable { detail },
    };
    let release = match plan_install(&manifest, platform, exe) {
        Ok(r) => r,
        Err(phase) => return phase,
    };
    // Milestone 76: a server that publishes a signature must publish a valid one. One that
    // publishes none (every server before v0.76) is trusted through HTTPS and its token.
    let keep = match (policy.public_key, fetch(&server.signature_url(), Some(&server.token), MAX_SIG_BYTES, None)) {
        (Some(_), Fetch::Body(sig)) => {
            let sig = String::from_utf8_lossy(&sig).trim().to_string();
            match policy.check_manifest(&bytes, Some(&sig)) {
                Ok(Trust::Signed) => Some(InstalledRelease {
                    manifest: String::from_utf8_lossy(&bytes).into_owned(),
                    signature: sig,
                }),
                Ok(Trust::Unsigned) => None,
                Err(detail) => return Phase::Failed { detail },
            }
        }
        _ => None,
    };
    download_and_stage(
        &server.download_url(platform),
        Some(&server.token),
        &release,
        manifest.label(),
        exe,
        job,
        keep,
    )
}

/// The secondary source: the latest GitHub release of `repo`. As a `fallback` for another
/// source it has nothing to say about builds of this very version: that source may have put
/// this one here, and will again.
fn run_github(
    repo: &str,
    policy: &TrustPolicy,
    platform: &str,
    exe: &Path,
    job: &UpdateJob,
    fallback: bool,
) -> Phase {
    let release_json = match fetch(
        &github_latest_release_url(repo),
        None,
        MAX_RELEASE_JSON_BYTES,
        Some("application/vnd.github+json"),
    ) {
        Fetch::Body(b) => b,
        Fetch::NotFound => {
            return Phase::Unreachable {
                detail: format!("GitHub has no published release of {repo}"),
            };
        }
        Fetch::Failed(e) => {
            return Phase::Unreachable {
                detail: format!("could not reach GitHub Releases of {repo} ({e})"),
            };
        }
    };
    let gh = match GitHubRelease::parse(&release_json) {
        Ok(r) => r,
        Err(detail) => return Phase::Unreachable { detail },
    };
    let Some(manifest_url) = gh.asset_url(poz2_net::release_sync::MANIFEST_NAME) else {
        return Phase::Unreachable {
            detail: format!("the GitHub release {} has no manifest.json", gh.tag_name),
        };
    };
    let bytes = match fetch(manifest_url, None, MAX_MANIFEST_BYTES, None) {
        Fetch::Body(b) => b,
        Fetch::NotFound | Fetch::Failed(_) => {
            return Phase::Unreachable {
                detail: format!("could not read the manifest of GitHub release {}", gh.tag_name),
            };
        }
    };
    let sig = match gh.asset_url(poz2_net::release_sync::MANIFEST_SIG_NAME) {
        Some(url) => match fetch(url, None, MAX_SIG_BYTES, None) {
            Fetch::Body(b) => Some(String::from_utf8_lossy(&b).trim().to_string()),
            _ => None,
        },
        None => None,
    };
    // Verify before reading a single field of the manifest.
    let trust = match policy.check_manifest(&bytes, sig.as_deref()) {
        Ok(t) => t,
        Err(detail) => return Phase::Failed { detail },
    };
    let manifest = match Manifest::parse(&bytes) {
        Ok(m) => m,
        Err(detail) => return Phase::Unreachable { detail },
    };
    if fallback && parse_version(&manifest.version) == parse_version(poz2_version::POZ2_VERSION) {
        return Phase::NoUpdate {
            detail: format!("{} is the newest version", poz2_version::build_version_label()),
        };
    }
    let release = match plan_install(&manifest, platform, exe) {
        Ok(r) => r,
        Err(phase) => return phase,
    };
    let Some(url) = gh.asset_url(&release.file).map(str::to_string) else {
        return Phase::Unreachable {
            detail: format!("the GitHub release {} has no {}", gh.tag_name, release.file),
        };
    };
    let keep = (trust == Trust::Signed).then(|| InstalledRelease {
        manifest: String::from_utf8_lossy(&bytes).into_owned(),
        signature: sig.unwrap_or_default(),
    });
    download_and_stage(&url, None, &release, manifest.label(), exe, job, keep)
}

/// Where a release file named by a host's signed manifest is downloaded from: the
/// manifest's own `url`, else the GitHub release `v<version>` of `repo`.
pub fn offer_download_url(release: &ReleaseFile, version: &str, repo: &str) -> Option<String> {
    if let Some(url) = release.url.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
        return url.starts_with("https://").then(|| url.to_string());
    }
    poz2_version::is_valid_github_repo(repo)
        .then(|| format!("https://github.com/{repo}/releases/download/v{version}/{}", release.file))
}

/// The lobby-host offer: verify the host's signed manifest, then fetch the file it names.
fn run_host_offer(
    offer: &poz2_net::HostReleaseOffer,
    policy: &TrustPolicy,
    platform: &str,
    exe: &Path,
    job: &UpdateJob,
) -> Phase {
    let trust = match offer.verify(policy.public_key.as_ref(), policy.allow_unsigned) {
        Ok(t) => t,
        Err(detail) => return Phase::Failed { detail },
    };
    let manifest = match Manifest::parse(offer.manifest.as_bytes()) {
        Ok(m) => m,
        Err(detail) => return Phase::Failed { detail },
    };
    let release = match plan_install(&manifest, platform, exe) {
        Ok(r) => r,
        Err(Phase::Unreachable { detail }) => return Phase::Failed { detail },
        Err(phase) => return phase,
    };
    let repo = find_live_update_json()
        .and_then(|(_, cfg)| cfg.ok())
        .map_or_else(|| poz2_version::github_repo().to_string(), |c| c.repo().to_string());
    let Some(url) = offer_download_url(&release, &manifest.version, &repo) else {
        return Phase::Failed {
            detail: format!("the host's release names no download address for {platform}"),
        };
    };
    let keep = (trust == poz2_net::OfferTrust::Signed).then(|| InstalledRelease {
        manifest: offer.manifest.clone(),
        signature: offer.signature.clone(),
    });
    download_and_stage(&url, None, &release, manifest.label(), exe, job, keep)
}

/// What the lobby says about a LAN host's newer release, and whether `[Update & Restart]`
/// may install it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostOfferPrompt {
    pub line: String,
    pub can_update: bool,
}

/// The prompt for the host's offer, or `None` when the host is not on a newer version (or
/// offers nothing).
pub fn host_offer_prompt(
    offer: Option<&poz2_net::HostReleaseOffer>,
    policy: &TrustPolicy,
) -> Option<HostOfferPrompt> {
    let offer = offer?;
    if !poz2_version::wire_is_newer_than_local(&offer.wire_version) {
        return None;
    }
    let host = poz2_version::display_wire(&offer.wire_version);
    Some(match offer.verify(policy.public_key.as_ref(), policy.allow_unsigned) {
        Ok(poz2_net::OfferTrust::Signed) => HostOfferPrompt {
            line: format!("The host runs the newer {host}: Ed25519-signed release verified. Update & Restart to join."),
            can_update: true,
        },
        Ok(poz2_net::OfferTrust::UnsignedOptIn) => HostOfferPrompt {
            line: format!(
                "The host runs the newer {host}: UNSIGNED custom build (allowed by your update.json; SHA-256 still checked)."
            ),
            can_update: true,
        },
        Err(why) => HostOfferPrompt {
            line: format!("The host runs the newer {host}, but {why}"),
            can_update: false,
        },
    })
}

// ---------------------------------------------------------------------------------------
// Bevy side
// ---------------------------------------------------------------------------------------

/// The updater's state in the app.
#[derive(Resource, Debug, Default)]
pub struct Updater {
    /// `update.json`, when one was found and parsed.
    pub config: Option<UpdateConfig>,
    /// The running program, for staging and swapping.
    pub exe: Option<PathBuf>,
    /// The current or last job.
    pub job: Option<Arc<UpdateJob>>,
    /// Started from the lobby: report every outcome instead of staying quiet.
    pub manual: bool,
    /// The player closed the overlay (Skip / Continue).
    pub dismissed: bool,
    /// A message the overlay shows once the job is over (swap failures).
    pub message: Option<String>,
    /// Milestone 76: the release key and the unsigned-build opt-in.
    pub policy: TrustPolicy,
    /// The player has said yes to a restart: with the banner's button, or with the lobby's
    /// `[Update & Restart]` before the download.
    pub restart: bool,
    /// How fast the download comes in.
    speed: Speed,
}

/// The speed of a download over the last few seconds.
#[derive(Debug, Default)]
struct Speed {
    /// When the bytes were counted last, and how many there were.
    counted: Option<(Instant, u64)>,
    /// Bytes a second.
    rate: f64,
}

impl Speed {
    /// Counted this often, or the number on screen cannot be read.
    const EVERY: Duration = Duration::from_millis(500);

    fn is_due(&self, now: Instant) -> bool {
        self.counted.is_none_or(|(at, _)| now.duration_since(at) >= Self::EVERY)
    }

    fn count(&mut self, now: Instant, done: u64) {
        if let Some((at, before)) = self.counted.filter(|(_, before)| *before <= done) {
            let new = (done - before) as f64 / now.duration_since(at).as_secs_f64().max(0.001);
            // One slow half second is no slow connection.
            self.rate = if self.rate > 0.0 { self.rate * 0.6 + new * 0.4 } else { new };
        } else {
            self.rate = 0.0;
        }
        self.counted = Some((now, done));
    }
}

impl Updater {
    /// The sources a check of this updater tries.
    pub fn sources(&self) -> Vec<Source> {
        sources_for(self.config.as_ref(), &self.policy)
    }

    /// Whether this bundle can update itself (an `update.json` or a release key).
    pub fn available(&self) -> bool {
        self.exe.is_some() && platform_key().is_some() && !self.sources().is_empty()
    }

    /// Whether a lobby host's offer could be installed (a real program to swap).
    pub fn can_take_host_offer(&self) -> bool {
        self.exe.is_some() && platform_key().is_some()
    }

    /// Start a check now. Ignored while one is checking or downloading.
    pub fn start(&mut self, manual: bool) {
        if let Some(job) = &self.job
            && matches!(job.phase(), Phase::Checking | Phase::Downloading { .. })
        {
            self.dismissed = false;
            self.manual |= manual;
            self.restart |= manual;
            return;
        }
        // It is here already and only waits for the restart.
        if self.is_ready() {
            (self.dismissed, self.restart) = (false, manual);
            return;
        }
        let Some(exe) = self.exe.clone() else {
            return;
        };
        let sources = self.sources();
        if sources.is_empty() {
            return;
        }
        let names: Vec<String> = sources
            .iter()
            .map(|s| match s {
                Source::Server(server) => server.manifest_url(),
                Source::Web { origin } => format!("{origin}/download"),
                Source::GitHub { repo } => format!("GitHub Releases of {repo}"),
                Source::HostOffer(offer) => {
                    format!("the lobby host's {}", poz2_version::display_wire(&offer.wire_version))
                }
            })
            .collect();
        crate::startup::log_line(&format!("Updater: checking {}", names.join(", then ")));
        self.job = Some(spawn_job(sources, self.policy.clone(), exe));
        self.manual = manual;
        self.restart = manual;
        self.speed = Speed::default();
        self.dismissed = false;
        self.message = None;
    }

    fn is_ready(&self) -> bool {
        self.message.is_none() && self.job.as_ref().is_some_and(|job| matches!(job.phase(), Phase::Ready { .. }))
    }

    fn ready_label(&self) -> Option<String> {
        match self.job.as_ref()?.phase() {
            Phase::Ready { label, .. } => Some(label),
            _ => None,
        }
    }

    /// Milestone 76: install the LAN host's newer release (signed lobby-host version sync).
    pub fn start_host_offer(&mut self, offer: poz2_net::HostReleaseOffer) {
        if let Some(job) = &self.job
            && matches!(job.phase(), Phase::Checking | Phase::Downloading { .. })
        {
            (self.dismissed, self.manual, self.restart) = (false, true, true);
            return;
        }
        // The very build is here already.
        let offered = Manifest::parse(offer.manifest.as_bytes()).map(|manifest| manifest.label());
        if self.is_ready() && offered.is_ok_and(|offered| self.ready_label().as_ref() == Some(&offered)) {
            (self.dismissed, self.restart) = (false, true);
            return;
        }
        let Some(exe) = self.exe.clone() else {
            return;
        };
        crate::startup::log_line(&format!(
            "Updater: taking the lobby host's {}",
            poz2_version::display_wire(&offer.wire_version)
        ));
        self.job = Some(spawn_job(vec![Source::HostOffer(offer)], self.policy.clone(), exe));
        self.manual = true;
        self.restart = true;
        self.speed = Speed::default();
        self.dismissed = false;
        self.message = None;
    }

    /// What the overlay should show now, or `None` to hide it.
    pub fn view(&self) -> Option<OverlayView> {
        if self.dismissed {
            return None;
        }
        if let Some(msg) = &self.message {
            return Some(OverlayView::message(msg.clone()));
        }
        let job = self.job.as_ref()?;
        let p = &job.progress;
        Some(match job.phase() {
            // The check at every launch is over before anybody could read about it.
            Phase::Checking if self.manual => OverlayView {
                title: "CHECKING FOR UPDATES".to_string(),
                detail: "This takes a moment.".to_string(),
                progress: None,
                go: None,
                button: Some("SKIP"),
            },
            Phase::Checking => return None,
            Phase::Downloading { label } => {
                let (done, total) = (p.done.load(Ordering::Relaxed), p.total.load(Ordering::Relaxed));
                let share = if total == 0 { 0.0 } else { (done as f32 / total as f32).clamp(0.0, 1.0) };
                OverlayView {
                    title: format!("UPDATE AVAILABLE \u{b7} {}", short_label(&label)),
                    detail: match total {
                        0 => "Starting the download...".to_string(),
                        _ if done >= total => "Downloaded. Checking its signature...".to_string(),
                        _ => {
                            let speed = if self.speed.rate > 0.0 { format!("  \u{b7}  {} MB/s", mb(self.speed.rate as u64)) } else { String::new() };
                            // Full only when it is.
                            format!("{}%  \u{b7}  {} of {} MB{speed}", (share * 100.0) as u32, mb(done), mb(total))
                        }
                    },
                    progress: Some(share),
                    go: None,
                    button: Some("SKIP"),
                }
            }
            Phase::Ready { label, .. } if self.restart => OverlayView {
                title: format!("UPDATE READY \u{b7} {}", short_label(&label)),
                detail: "Restarting...".to_string(),
                progress: Some(1.0),
                go: None,
                button: None,
            },
            Phase::Ready { label, .. } => OverlayView {
                title: format!("UPDATE READY \u{b7} {}", short_label(&label)),
                detail: "Downloaded and verified.".to_string(),
                progress: Some(1.0),
                go: Some("RESTART TO APPLY"),
                button: Some("LATER"),
            },
            Phase::Failed { detail } => OverlayView { title: "UPDATE FAILED".to_string(), ..OverlayView::message(detail) },
            Phase::NoUpdate { detail } | Phase::Unreachable { detail } if self.manual => {
                OverlayView::message(detail)
            }
            Phase::NoUpdate { .. } | Phase::Unreachable { .. } | Phase::Cancelled => return None,
        })
    }
}

/// `v0.67.0 (abc1234)` -> `v0.67.0`.
fn short_label(label: &str) -> &str {
    label.split(' ').next().unwrap_or(label)
}

fn mb(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1_048_576.0)
}

/// The overlay's content.
#[derive(Clone, Debug, PartialEq)]
pub struct OverlayView {
    pub title: String,
    pub detail: String,
    /// Bar fill `0..=1`, or no bar.
    pub progress: Option<f32>,
    /// The button that applies the update.
    pub go: Option<&'static str>,
    /// The one that puts the banner away.
    pub button: Option<&'static str>,
}

impl OverlayView {
    fn message(detail: String) -> OverlayView {
        OverlayView {
            title: "PLATOON OF ZEROES 2 UPDATE".to_string(),
            detail,
            progress: None,
            go: None,
            button: Some("CLOSE"),
        }
    }
}

/// Read `update.json` and start the launch check, unless `skip` (`--no-update`, capture,
/// benchmark) or a test build. Also clears a previous update's leftovers.
pub fn launch_updater(skip: bool) -> Updater {
    let exe = std::env::current_exe().ok();
    if let Some(exe) = &exe {
        cleanup_leftovers(exe);
    }
    if skip || cfg!(test) {
        return Updater::default();
    }
    let exe_dir = exe.as_deref().and_then(Path::parent);
    let data_dir = poz2_vfs::poz2_data_dir();
    let legacy_dir = poz2_vfs::legacy_data_dir();
    let data_dirs: Vec<&Path> = [data_dir.as_deref(), legacy_dir.as_deref()].into_iter().flatten().collect();
    let config = match find_update_json(exe_dir, &data_dirs) {
        Some((path, Ok(cfg))) => {
            crate::startup::log_line(&format!(
                "Updater: using {} ({})",
                path.display(),
                cfg.url().unwrap_or("no token server")
            ));
            Some(cfg)
        }
        Some((path, Err(e))) => {
            crate::startup::log_line(&format!("Updater: ignoring {}: {e}", path.display()));
            None
        }
        None => None,
    };
    let policy = TrustPolicy::for_config(config.as_ref());
    crate::startup::log_line(if policy.public_key.is_some() {
        "Updater: release signatures are verified with this build's Ed25519 key"
    } else {
        "Updater: development build without a release key (signed releases cannot be verified)"
    });
    let mut updater = Updater {
        config,
        exe,
        policy,
        ..Updater::default()
    };
    if updater.available() {
        updater.start(false);
    }
    updater
}

const OVERLAY_Z: i32 = 9_000;
/// In the open middle of the War Room, between its rails and under its header.
const BANNER_TOP: f32 = 66.0;
const BANNER_W: f32 = 540.0;

#[derive(Component)]
pub struct UpdateOverlayRoot;
#[derive(Component)]
pub struct UpdateOverlayTitle;
#[derive(Component)]
pub struct UpdateOverlayDetail;
#[derive(Component)]
pub struct UpdateOverlayBar;
#[derive(Component)]
pub struct UpdateOverlayBarFill;
#[derive(Component)]
pub struct UpdateOverlayButton;
#[derive(Component)]
pub struct UpdateOverlayButtonText;
/// `RESTART TO APPLY`, and its letters.
#[derive(Component)]
pub struct UpdateOverlayGo;
#[derive(Component)]
pub struct UpdateOverlayGoText;

/// Milestone 67: the lobby banner's `[Update & Restart]` button.
#[derive(Component)]
pub struct LobbyUpdateRestartButton;

/// Spawn the (hidden) banner of the updater. What lies around it can be clicked all the while.
pub fn spawn_update_overlay(mut commands: Commands) {
    let whole = Node {
        position_type: PositionType::Absolute,
        left: Val::Px(0.0),
        top: Val::Px(BANNER_TOP),
        width: Val::Percent(100.0),
        justify_content: JustifyContent::Center,
        display: Display::None,
        ..default()
    };
    commands
        .spawn((UpdateOverlayRoot, ThemeRoot, DarkGround, whole, FocusPolicy::Pass, Pickable::IGNORE, GlobalZIndex(OVERLAY_Z)))
        .with_children(|root| {
            let plate = Node {
                width: Val::Px(BANNER_W),
                max_width: Val::Percent(92.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(9.0),
                padding: UiRect::axes(Val::Px(18.0), Val::Px(12.0)),
                ..default()
            };
            root.spawn((Skin::Room, plate, BackgroundColor(Color::NONE), BorderColor::all(Color::NONE), FocusPolicy::Block)).with_children(|plate| {
                plate.spawn(row(8.0)).with_children(|line| {
                    let words = Node {
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(3.0),
                        flex_grow: 1.0,
                        flex_basis: Val::Px(0.0),
                        min_width: Val::Px(0.0),
                        ..default()
                    };
                    line.spawn(words).with_children(|words| {
                        text(words, "", 20.0, PAPER, None, (UpdateOverlayTitle, Face::Display));
                        text(words, "", 15.0, MUTED, None, (UpdateOverlayDetail, Face::Strong));
                    });
                    let go = (UpdateOverlayGo, ThemedButton::Chip);
                    button(line, go, "", UpdateOverlayGoText, Val::Px(170.0), 38.0, 19.0, GO, GO_EDGE);
                    let away = (UpdateOverlayButton, ThemedButton::Link);
                    button(line, away, "", UpdateOverlayButtonText, Val::Px(64.0), 38.0, 17.0, ROW_BG, STEEL_EDGE);
                });
                let track = Node { width: Val::Percent(100.0), height: Val::Px(5.0), flex_shrink: 0.0, ..default() };
                plate.spawn((UpdateOverlayBar, Skin::Track, track, BackgroundColor(Color::NONE))).with_child((
                    UpdateOverlayBarFill,
                    Skin::Bar(Ink::Accent),
                    Node { width: Val::Percent(0.0), height: Val::Percent(100.0), ..default() },
                    BackgroundColor(Color::NONE),
                ));
            });
        });
}

/// What the banner is made of, and what each part shows or hides with.
#[derive(SystemParam)]
pub struct Banner<'w, 's> {
    nodes: ParamSet<
        'w,
        's,
        (
            Query<'w, 's, &'static mut Node, With<UpdateOverlayRoot>>,
            Query<'w, 's, &'static mut Node, With<UpdateOverlayBar>>,
            Query<'w, 's, &'static mut Node, With<UpdateOverlayBarFill>>,
            Query<'w, 's, &'static mut Node, With<UpdateOverlayGo>>,
            Query<'w, 's, &'static mut Node, With<UpdateOverlayButton>>,
        ),
    >,
    texts: ParamSet<
        'w,
        's,
        (
            Query<'w, 's, &'static mut Text, With<UpdateOverlayTitle>>,
            Query<'w, 's, &'static mut Text, With<UpdateOverlayDetail>>,
            Query<'w, 's, &'static mut Text, With<UpdateOverlayGoText>>,
            Query<'w, 's, &'static mut Text, With<UpdateOverlayButtonText>>,
        ),
    >,
}

impl Banner<'_, '_> {
    fn show(&mut self, view: Option<&OverlayView>) {
        fn turn(nodes: &mut Query<&mut Node, impl QueryFilter>, on: bool) {
            nodes.iter_mut().for_each(|mut node| set_display(&mut node, on));
        }
        turn(&mut self.nodes.p0(), view.is_some());
        let Some(view) = view else { return };
        turn(&mut self.nodes.p1(), view.progress.is_some());
        turn(&mut self.nodes.p3(), view.go.is_some());
        turn(&mut self.nodes.p4(), view.button.is_some());
        let fill = Val::Percent(view.progress.unwrap_or(0.0) * 100.0);
        for mut node in &mut self.nodes.p2() {
            if node.width != fill {
                node.width = fill;
            }
        }
        set_text(&mut self.texts.p0(), &view.title);
        set_text(&mut self.texts.p1(), &view.detail);
        set_text(&mut self.texts.p2(), view.go.unwrap_or(""));
        set_text(&mut self.texts.p3(), view.button.unwrap_or(""));
    }
}

/// Fill the banner from [`Updater::view`]. A verified build is swapped in, and the game started
/// again, once the player has said so. A running match is not disturbed: the banner is there again
/// when the menu is.
pub fn update_overlay(
    mut updater: ResMut<Updater>,
    mut exit: MessageWriter<AppExit>,
    lobby: Option<Res<crate::lobby::LobbyState>>,
    mut banner: Banner,
    mut applied: Local<bool>,
) {
    let on_menu = lobby.is_none_or(|lobby| lobby.open && !lobby.loading_visible);
    // Whoever goes into a match while it downloads is asked again afterwards.
    if !on_menu && updater.restart {
        updater.restart = false;
    }
    // A verified build: swap it in and restart, once.
    if !*applied
        && updater.restart
        && updater.message.is_none()
        && let Some(job) = updater.job.clone()
        && let Phase::Ready { label, staged, sha256, keep } = job.phase()
        && let Some(exe) = updater.exe.clone()
    {
        *applied = true;
        match unchanged(&staged, &sha256).and_then(|()| swap_in(&exe, &staged)).and_then(|()| relaunch(&exe)) {
            Ok(()) => {
                // Milestone 76: remember the signed release, so hosting can offer it.
                if let (Some(keep), Some(dir)) = (keep, poz2_vfs::poz2_data_dir())
                    && let Err(e) = keep.save(&dir)
                {
                    crate::startup::log_line(&format!("Updater: could not keep the signed manifest ({e})"));
                }
                crate::startup::log_line(&format!("Updater: installed {label}; restarting"));
                exit.write(AppExit::Success);
            }
            Err(e) => {
                crate::startup::log_line(&format!("Updater: could not install {label} ({e})"));
                updater.message = Some(format!(
                    "Could not install {label} beside the game ({e}). Nothing was changed."
                ));
                (updater.dismissed, updater.restart) = (false, false);
                // The next try begins with a download of its own.
                job.set(Phase::Failed { detail: e.to_string() });
                *applied = false;
            }
        }
    }

    let now = Instant::now();
    if let Some(done) = updater.job.as_ref().map(|job| job.progress.done.load(Ordering::Relaxed))
        && done > 0
        && updater.speed.is_due(now)
    {
        updater.speed.count(now, done);
    }
    banner.show(updater.view().filter(|_| on_menu).as_ref());
}

fn set_text(q: &mut Query<&mut Text, impl QueryFilter>, value: &str) {
    for mut t in q.iter_mut() {
        if t.0 != value {
            t.0 = value.to_string();
        }
    }
}

/// Restart into the new build; or put the banner away, which ends a check or a download.
pub fn handle_overlay_button(
    press_q: Query<&Interaction, (Changed<Interaction>, With<UpdateOverlayButton>)>,
    go_q: Query<&Interaction, (Changed<Interaction>, With<UpdateOverlayGo>)>,
    mut updater: ResMut<Updater>,
) {
    if go_q.iter().any(|i| *i == Interaction::Pressed) && updater.is_ready() {
        updater.restart = true;
        return;
    }
    if !press_q.iter().any(|i| *i == Interaction::Pressed) {
        return;
    }
    if let Some(job) = &updater.job {
        job.progress.cancel.store(true, Ordering::Relaxed);
    }
    (updater.dismissed, updater.restart) = (true, false);
    updater.message = None;
}

/// The prompt for the current lobby's host offer (LAN lobbies only).
pub fn lobby_host_prompt(updater: &Updater, lobby: &crate::lobby::LobbyState) -> Option<HostOfferPrompt> {
    if !updater.can_take_host_offer() {
        return None;
    }
    host_offer_prompt(lobby.lobby.host_release.as_deref(), &updater.policy)
}

/// Show the lobby banner's `[Update & Restart]` only for bundles that can update, or when
/// the LAN host offers a newer release this build can verify.
pub fn sync_lobby_update_button(
    updater: Res<Updater>,
    lobby: Option<Res<crate::lobby::LobbyState>>,
    mut q: Query<&mut Node, With<LobbyUpdateRestartButton>>,
) {
    let host_ok = lobby
        .as_deref()
        .and_then(|l| lobby_host_prompt(&updater, l))
        .is_some_and(|p| p.can_update);
    let display = if updater.available() || host_ok { Display::Flex } else { Display::None };
    for mut node in &mut q {
        if node.display != display {
            node.display = display;
        }
    }
}

/// `[Update & Restart]` on the version-mismatch banner: the LAN host's newer signed
/// release when it offers one this build can verify, else the launch flow, reported in
/// full.
pub fn handle_lobby_update_button(
    press_q: Query<&Interaction, (Changed<Interaction>, With<LobbyUpdateRestartButton>)>,
    lobby: Option<Res<crate::lobby::LobbyState>>,
    mut updater: ResMut<Updater>,
) {
    if !press_q.iter().any(|i| *i == Interaction::Pressed) {
        return;
    }
    let offer = lobby.as_deref().and_then(|l| {
        lobby_host_prompt(&updater, l)
            .filter(|p| p.can_update)
            .and(l.lobby.host_release.as_deref().cloned())
    });
    if let Some(offer) = offer {
        updater.start_host_offer(offer);
    } else if updater.available() {
        updater.start(true);
    }
}

/// A download half way, or done, for the tour. There is no program to swap.
pub fn stage_update_demo(updater: &mut Updater, ready: bool) {
    const MB: u64 = 1_048_576;
    let label = "v0.97.0 (abc1234)".to_string();
    let job = UpdateJob::new();
    job.progress.total.store(118 * MB, Ordering::Relaxed);
    job.progress.done.store(if ready { 118 * MB } else { 73 * MB }, Ordering::Relaxed);
    job.set(if ready { Phase::Ready { label, staged: PathBuf::new(), sha256: String::new(), keep: None } } else { Phase::Downloading { label } });
    // Nothing is counted while the picture is taken.
    let counted = Some((Instant::now() + Duration::from_secs(3_600), 73 * MB));
    *updater = Updater { job: Some(Arc::new(job)), speed: Speed { counted, rate: 6.4 * MB as f64 }, ..Updater::default() };
}

/// Register the overlay and lobby-button systems.
pub fn add_updater_systems(app: &mut App) {
    app.add_systems(Startup, spawn_update_overlay).add_systems(
        Update,
        (
            handle_lobby_update_button,
            handle_overlay_button,
            sync_lobby_update_button,
            update_overlay,
        )
            .chain(),
    );
}

#[cfg(test)]
mod tests {
    use crate::ui_button::Interaction;
    use super::*;
    use std::sync::atomic::AtomicU32;

    static SEQ: AtomicU32 = AtomicU32::new(0);

    fn temp_dir() -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "poz2-updater-test-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    /// The server reads the version up to the space and the system between the brackets.
    #[test]
    fn the_server_is_told_the_version_and_the_system() {
        let agent = user_agent();
        let (client, system) = agent.split_once(' ').expect("two words");
        assert_eq!(client, format!("poz2-client/{}", poz2_version::wire_version()));
        assert_eq!(system, if cfg!(windows) { "(windows)" } else { "(linux)" });
    }

    fn sha_hex(bytes: &[u8]) -> String {
        hex(&Sha256::digest(bytes))
    }

    fn compare_builds(version: &str, commit: &str, our_version: &str, our_commit: &str) -> Verdict {
        let published = Manifest {
            version: version.into(),
            commit: commit.into(),
            tree_stamp: None,
            platforms: BTreeMap::new(),
        };
        super::compare_builds(&published.wire(), &format!("{our_version}+{our_commit}"))
    }

    #[test]
    fn m67_version_comparison() {
        use Verdict::*;
        assert_eq!(compare_builds("0.67.0", "bbbbbbb", "0.66.0", "aaaaaaa"), Update);
        assert_eq!(compare_builds("1.0.0", "x", "0.99.9", "y"), Update);
        assert_eq!(compare_builds("0.66.1", "x", "0.66.0", "x"), Update);
        assert_eq!(compare_builds("0.65.0", "bbbbbbb", "0.66.0", "aaaaaaa"), LocalNewer);
        // Same version, rebuilt from another commit: update.
        assert_eq!(compare_builds("0.66.0", "bbbbbbb", "0.66.0", "aaaaaaa"), Update);
        // Garbage never updates.
        assert_eq!(compare_builds("latest", "x", "0.66.0", "y"), UpToDate);
        assert_eq!(parse_version("0.66.0"), Some((0, 66, 0)));
        assert_eq!(parse_version("v0.66.0"), Some((0, 66, 0)));
        assert_eq!(parse_version("0.66"), None);
        assert_eq!(parse_version("0.66.0.1"), None);
        assert!(parse_version("0.100.0") > parse_version("0.99.0"));
    }

    #[test]
    fn m67_identical_build_never_loops() {
        use Verdict::*;
        assert_eq!(compare_builds("0.66.0", "abc1234", "0.66.0", "abc1234"), UpToDate);
        assert_eq!(compare_builds("0.66.0", "ABC1234", "0.66.0", "abc1234"), UpToDate);
        // A dev build without git info, or a manifest without a commit: same build.
        assert_eq!(compare_builds("0.66.0", "abc1234", "0.66.0", "unknown"), UpToDate);
        assert_eq!(compare_builds("0.66.0", "", "0.66.0", "abc1234"), UpToDate);
        // This binary against a manifest of itself.
        assert_eq!(
            compare_builds(
                poz2_version::POZ2_VERSION,
                poz2_version::POZ2_GIT_SHA,
                poz2_version::POZ2_VERSION,
                poz2_version::POZ2_GIT_SHA
            ),
            UpToDate
        );
    }

    #[test]
    fn m67_download_with_matching_sha256_is_kept() {
        let dir = temp_dir();
        let body: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let dest = dir.join("poz2-client.new");
        let progress = Progress::default();
        download_verified(&mut &body[..], &dest, body.len() as u64, &sha_hex(&body), &progress)
            .unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), body);
        assert_eq!(progress.done.load(Ordering::Relaxed), body.len() as u64);
        assert_eq!(progress.total.load(Ordering::Relaxed), body.len() as u64);
        assert_eq!(sha256_file(&dest).unwrap(), sha_hex(&body));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn m67_corrupt_download_is_rejected_and_deleted() {
        let dir = temp_dir();
        let good = b"the real build".to_vec();
        let mut bad = good.clone();
        bad[3] ^= 0x40;
        let dest = dir.join("poz2-client.new");
        let progress = Progress::default();
        let err = download_verified(&mut &bad[..], &dest, good.len() as u64, &sha_hex(&good), &progress)
            .unwrap_err();
        assert_eq!(err, DownloadError::ChecksumMismatch);
        assert!(!dest.exists(), "a damaged download must not stay on disk");
        // Short and long downloads are refused too.
        let err = download_verified(&mut &good[..5], &dest, good.len() as u64, &sha_hex(&good), &progress)
            .unwrap_err();
        assert!(matches!(err, DownloadError::WrongSize { .. }), "{err:?}");
        let long = [good.clone(), b"extra".to_vec()].concat();
        let err = download_verified(&mut &long[..], &dest, good.len() as u64, &sha_hex(&good), &progress)
            .unwrap_err();
        assert!(matches!(err, DownloadError::WrongSize { .. }), "{err:?}");
        assert!(!dest.exists());
        // Cancelled (Skip): nothing left behind.
        progress.cancel.store(true, Ordering::Relaxed);
        let err = download_verified(&mut &good[..], &dest, good.len() as u64, &sha_hex(&good), &progress)
            .unwrap_err();
        assert_eq!(err, DownloadError::Cancelled);
        assert!(!dest.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn m67_missing_update_json_skips() {
        let exe_dir = temp_dir();
        let data_dir = temp_dir();
        assert!(find_update_json(Some(&exe_dir), &[&data_dir]).is_none());
        assert!(find_update_json(None, &[]).is_none());
        // A test build never starts a check, even with update.json present.
        let updater = launch_updater(false);
        assert!(updater.job.is_none());
        assert!(updater.view().is_none());
        let _ = std::fs::remove_dir_all(exe_dir);
        let _ = std::fs::remove_dir_all(data_dir);
    }

    #[test]
    fn m67_update_json_beside_the_program_wins_and_is_validated() {
        let exe_dir = temp_dir();
        let data_dir = temp_dir();
        std::fs::write(
            data_dir.join(UPDATE_JSON),
            r#"{"url":"https://data.example/","token":"data-token-123456"}"#,
        )
        .unwrap();
        let (path, cfg) = find_update_json(Some(&exe_dir), &[&data_dir]).unwrap();
        assert_eq!(path, data_dir.join(UPDATE_JSON));
        assert_eq!(cfg.unwrap().url(), Some("https://data.example"));
        std::fs::write(
            exe_dir.join(UPDATE_JSON),
            r#"{"url":"https://exe.example","token":" exe-token-123456 "}"#,
        )
        .unwrap();
        let (path, cfg) = find_update_json(Some(&exe_dir), &[&data_dir]).unwrap();
        assert_eq!(path, exe_dir.join(UPDATE_JSON));
        let cfg = cfg.unwrap();
        let server = cfg.server.clone().unwrap();
        assert_eq!(server.token, "exe-token-123456");
        assert_eq!(server.manifest_url(), "https://exe.example/api/update/manifest");
        assert_eq!(server.signature_url(), "https://exe.example/api/update/signature");
        assert_eq!(server.download_url("windows"), "https://exe.example/api/update/download/windows");
        assert!(!format!("{cfg:?}").contains("exe-token"), "Debug must redact the token");
        // Plain http to another host, and empty tokens, are refused; errors hide the token.
        let err = UpdateConfig::parse(r#"{"url":"http://evil.example","token":"secret-abcdef"}"#)
            .unwrap_err();
        assert!(!err.contains("secret-abcdef"), "{err}");
        assert!(UpdateConfig::parse(r#"{"url":"https://x.example","token":"  "}"#).is_err());
        assert!(UpdateConfig::parse(r#"{"url":"http://127.0.0.1:8080","token":"t"}"#).is_ok());
        assert!(UpdateConfig::parse("not json").is_err());
        let _ = std::fs::remove_dir_all(exe_dir);
        let _ = std::fs::remove_dir_all(data_dir);
    }

    #[test]
    fn m67_manifest_parses_and_checks_its_release() {
        let sha = "a".repeat(64);
        let text = format!(
            r#"{{"version":"0.67.0","commit":"abc1234","platforms":{{
                "linux":{{"file":"poz2-client-linux","size":1234,"sha256":"{sha}"}},
                "windows":{{"file":"poz2-client-windows.exe","size":0,"sha256":"{sha}"}}}}}}"#
        );
        let m = Manifest::parse(text.as_bytes()).unwrap();
        assert_eq!(m.label(), "v0.67.0 (abc1234)");
        assert_eq!(m.release_for("linux").unwrap().size, 1234);
        assert!(m.release_for("windows").is_err(), "size 0 is refused");
        assert!(m.release_for("macos").is_err());
        assert!(Manifest::parse(br#"{"version":"new","commit":"x"}"#).is_err());
    }

    #[test]
    fn m67_staged_swap_replaces_the_program_and_keeps_configs() {
        let dir = temp_dir();
        let exe = dir.join(if cfg!(windows) { "poz2-client.exe" } else { "poz2-client" });
        std::fs::write(&exe, b"old build").unwrap();
        for keep in ["server.json", "update.json", "options.json", "keybinds.json", "profiles.json"] {
            std::fs::write(dir.join(keep), keep).unwrap();
        }
        let staged = staged_path(&exe);
        assert_eq!(
            staged.file_name().unwrap().to_string_lossy(),
            format!("{}.new", exe.file_name().unwrap().to_string_lossy())
        );
        let body = b"new build".to_vec();
        download_verified(&mut &body[..], &staged, body.len() as u64, &sha_hex(&body), &Progress::default())
            .unwrap();
        swap_in(&exe, &staged).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new build");
        assert!(!staged.exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&exe).unwrap().permissions().mode() & 0o777, 0o755);
        }
        for keep in ["server.json", "update.json", "options.json", "keybinds.json", "profiles.json"] {
            assert_eq!(std::fs::read_to_string(dir.join(keep)).unwrap(), keep, "{keep}");
        }
        // Leftovers of a Windows-style swap are cleared on the next start.
        std::fs::write(old_path(&exe), b"previous").unwrap();
        let second = free_old_path(&exe);
        assert_eq!(second, old_path(&exe), "nobody runs it, so its name is free again");
        std::fs::write(old_path(&exe), b"previous").unwrap();
        std::fs::write(sibling_with_suffix(&exe, ".old2"), b"the one before").unwrap();
        std::fs::write(staged_path(&exe), b"half a downl").unwrap();
        cleanup_leftovers(&exe);
        assert_eq!(leftovers(&exe), Vec::<PathBuf>::new());
        assert!(!old_path(&exe).exists());
        assert!(exe.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Live check of the pure-Rust HTTPS stack against a real update server (network
    /// needed): `POZ2_LIVE_UPDATE_URL=https://… cargo test -p poz2-render --bin poz2-client
    /// m67_live_tls -- --ignored`. A wrong token must get the plain 404, which proves the TLS
    /// handshake worked.
    #[test]
    #[ignore = "needs the network and POZ2_LIVE_UPDATE_URL"]
    fn m67_live_tls_handshake_and_wrong_token_404() {
        assert!(tls_cpu_supported());
        let url = std::env::var("POZ2_LIVE_UPDATE_URL").expect("POZ2_LIVE_UPDATE_URL");
        let cfg = UpdateConfig::parse(&serde_json::json!({ "url": url, "token": "definitely-not-the-token" }).to_string())
            .unwrap();
        let server = cfg.server.unwrap();
        let res = agent(Some(CHECK_TIMEOUT))
            .get(&server.manifest_url())
            .header(TOKEN_HEADER, &server.token)
            .call();
        assert!(matches!(res, Err(ureq::Error::StatusCode(404))), "{res:?}");
        let res = agent(Some(CHECK_TIMEOUT)).get(&format!("{}/healthz", server.url)).call();
        assert!(res.is_ok(), "{res:?}");
    }

    /// End to end against a running `poz2-web` that publishes a different build:
    /// `POZ2_E2E_URL=http://127.0.0.1:18080 POZ2_E2E_TOKEN_FILE=… cargo test -p
    /// poz2-render --bin poz2-client m67_e2e -- --ignored`. Checks the manifest, the
    /// download, the SHA-256, the staged file and the swap, on temp files only.
    #[test]
    #[ignore = "needs a running poz2-web with a release"]
    fn m67_e2e_check_download_verify_and_swap() {
        let url = std::env::var("POZ2_E2E_URL").expect("POZ2_E2E_URL");
        let token_file = std::env::var("POZ2_E2E_TOKEN_FILE").expect("POZ2_E2E_TOKEN_FILE");
        let token = std::fs::read_to_string(token_file).unwrap();
        let cfg = UpdateConfig::parse(&serde_json::json!({ "url": url, "token": token.trim() }).to_string())
            .unwrap();
        let dir = temp_dir();
        let exe = dir.join("poz2-client");
        std::fs::write(&exe, b"current build").unwrap();
        let job = UpdateJob::new();
        let policy = TrustPolicy::default();
        let phase = run_job(&[Source::Server(cfg.server.clone().unwrap())], &policy, &exe, &job);
        let Phase::Ready { staged, label, .. } = phase else {
            panic!("expected a verified download, got {phase:?}");
        };
        assert_eq!(staged, staged_path(&exe));
        let done = job.progress.done.load(Ordering::Relaxed);
        assert_eq!(done, std::fs::metadata(&staged).unwrap().len(), "{label}");
        assert_eq!(done, job.progress.total.load(Ordering::Relaxed));
        swap_in(&exe, &staged).unwrap();
        assert_eq!(std::fs::metadata(&exe).unwrap().len(), done);
        // A wrong token is a quiet "unreachable", never an update.
        let bad = UpdateConfig::parse(&serde_json::json!({ "url": url, "token": "wrong-token-123456" }).to_string())
            .unwrap();
        let phase = run_job(&[Source::Server(bad.server.unwrap())], &policy, &exe, &UpdateJob::new());
        assert!(matches!(phase, Phase::Unreachable { .. }), "{phase:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    fn test_key() -> poz2_version::release::SecretKey {
        poz2_version::release::SecretKey::from_hex(&"5a".repeat(32)).unwrap()
    }

    fn signed_policy() -> TrustPolicy {
        TrustPolicy {
            public_key: Some(test_key().public_key()),
            allow_unsigned: false,
        }
    }

    #[test]
    fn m76_update_json_keys_are_all_optional_and_checked() {
        // An empty config (GitHub only, default repo).
        let cfg = UpdateConfig::parse("{}").unwrap();
        assert_eq!(cfg.server, None);
        assert_eq!(cfg.repo(), poz2_version::github_repo());
        assert!(!cfg.allow_unsigned);
        assert_eq!(cfg.bug_report_site(), None);
        // Every key.
        let cfg = UpdateConfig::parse(
            r#"{"url":"https://friends.example","token":"tok-123456789012","github_repo":"some-org/poz2",
                "bug_report_url":"https://bugs.example/form","allow_unsigned":true}"#,
        )
        .unwrap();
        assert_eq!(cfg.repo(), "some-org/poz2");
        assert!(cfg.allow_unsigned);
        assert_eq!(cfg.bug_report_site().as_deref(), Some("https://bugs.example/form"));
        // The legacy private portal: the token server's own page.
        let legacy = UpdateConfig::parse(r#"{"url":"https://friends.example/","token":"tok-123456789012"}"#).unwrap();
        assert_eq!(legacy.bug_report_site().as_deref(), Some("https://friends.example/"));
        // Pages of the community site are under its own address, whatever page the config names.
        assert_eq!(cfg.web_origin().as_deref(), Some("https://friends.example"));
        let form = UpdateConfig::parse(r#"{"bug_report_url":"https://bugs.example:8443/form?x=1"}"#).unwrap();
        assert_eq!(form.web_origin().as_deref(), Some("https://bugs.example:8443"));
        assert_eq!(UpdateConfig::parse("{}").unwrap().web_origin(), None);
        // Half a server, bad repos and plain-http bug pages are refused; no error shows the token.
        for bad in [
            r#"{"url":"https://x.example"}"#,
            r#"{"token":"tok-secret-99999"}"#,
            r#"{"github_repo":"not a repo"}"#,
            r#"{"github_repo":"a/b/c"}"#,
            r#"{"bug_report_url":"http://evil.example"}"#,
            r#"{"url":"https://x.example","token":"tok-secret-99999","allow_unsigned":"tok-secret-99999"}"#,
        ] {
            let err = UpdateConfig::parse(bad).unwrap_err();
            assert!(!err.contains("tok-secret"), "{err}");
        }
    }

    #[test]
    fn m76_sources_primary_server_then_github_only_when_verifiable() {
        let server_cfg = UpdateConfig::parse(r#"{"url":"https://friends.example","token":"tok-123456789012"}"#).unwrap();
        let dev = TrustPolicy::default();
        // A development build (no key): the token server only; GitHub would be unverifiable.
        assert_eq!(sources_for(Some(&server_cfg), &dev), vec![Source::Server(server_cfg.server.clone().unwrap())]);
        assert!(sources_for(None, &dev).is_empty());
        // A release build: the server first, GitHub second.
        let signed = signed_policy();
        let sources = sources_for(Some(&server_cfg), &signed);
        assert_eq!(sources.len(), 2);
        assert!(matches!(&sources[0], Source::Server(_)));
        assert_eq!(sources[1], Source::GitHub { repo: poz2_version::github_repo().to_string() });
        // No update.json at all: the project's site, then GitHub.
        let site = poz2_version::baked_web_origin().map(|o| Source::Web { origin: o.trim_end_matches('/').to_string() });
        let with_site = |repo: &str| -> Vec<Source> {
            site.iter().cloned().chain([Source::GitHub { repo: repo.to_string() }]).collect()
        };
        assert_eq!(sources_for(None, &signed), with_site(poz2_version::github_repo()));
        // Opting in to unsigned builds also allows GitHub without a key.
        let unsigned = TrustPolicy { public_key: None, allow_unsigned: true };
        let cfg = UpdateConfig::parse(r#"{"github_repo":"me/fork"}"#).unwrap();
        assert_eq!(sources_for(Some(&cfg), &unsigned), with_site("me/fork"));
        assert_eq!(github_latest_release_url("me/fork"), "https://api.github.com/repos/me/fork/releases/latest");
    }

    /// A site that serves `files` by path, and what it was asked for.
    fn site(files: Vec<(String, Vec<u8>)>) -> (String, Arc<Mutex<Vec<String>>>) {
        use std::io::{BufRead, BufReader};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok);
                let path = lines.next().and_then(|l| l.split(' ').nth(1).map(str::to_string)).unwrap_or_default();
                lines.take_while(|l| !l.is_empty()).for_each(drop);
                log.lock().unwrap().push(path.clone());
                let file = files.iter().find(|(p, _)| path.split('?').next() == Some(p));
                let (status, body) = file.map_or(("404 Not Found", &[][..]), |(_, b)| ("200 OK", b));
                let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(body));
            }
        });
        (origin, asked)
    }

    fn release_json(version: &str, commit: &str, build: &[u8]) -> Vec<u8> {
        let file = serde_json::json!({ "file": "poz2-client", "size": build.len(), "sha256": sha_hex(build) });
        let platforms = serde_json::json!({ "linux": file, "windows": file });
        serde_json::json!({ "version": version, "commit": commit, "platforms": platforms }).to_string().into_bytes()
    }

    fn published(manifest: &[u8], sig: &str, build: &[u8]) -> Vec<(String, Vec<u8>)> {
        let platform = platform_key().unwrap();
        [("manifest.json", manifest), ("manifest.json.sig", sig.as_bytes()), (platform, build)]
            .map(|(name, body)| (format!("/download/{name}"), body.to_vec()))
            .to_vec()
    }

    /// PT-10: a signed release from the project's site is staged, and its address names the
    /// build, so that no cache on the way hands out the last one.
    #[test]
    fn the_projects_site_updates_the_game() {
        let dir = temp_dir();
        let exe = dir.join("poz2-client");
        std::fs::write(&exe, b"current build").unwrap();
        let build = b"the next build".to_vec();
        let manifest = release_json("99.0.0", "abc1234", &build);
        let (origin, asked) = site(published(&manifest, &test_key().sign_bytes(&manifest), &build));
        let sources = [Source::Web { origin }];
        let phase = run_job(&sources, &signed_policy(), &exe, &UpdateJob::new());
        let Phase::Ready { label, staged, keep, .. } = phase else { panic!("{phase:?}") };
        assert_eq!(label, "v99.0.0 (abc1234)");
        assert_eq!(std::fs::read(&staged).unwrap(), build);
        assert_eq!(keep.unwrap().manifest.as_bytes(), manifest, "a host can offer it on");
        let last = asked.lock().unwrap().last().cloned().unwrap();
        assert_eq!(last, format!("/download/{}?v=99.0.0-abc1234", platform_key().unwrap()));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Halfway through publishing, the signature or the file belongs to the other release.
    /// That is no update and no error either, and nothing stays on the disk.
    #[test]
    fn a_release_that_is_still_being_published_is_left_for_later() {
        let dir = temp_dir();
        let exe = dir.join("poz2-client");
        std::fs::write(&exe, b"current build").unwrap();
        let (old, new) = (b"the last build".to_vec(), b"the next build".to_vec());
        let (before, now) = (release_json("98.0.0", "aaaaaaa", &old), release_json("99.0.0", "abc1234", &new));
        let sign = |m: &[u8]| test_key().sign_bytes(m);
        for (name, files) in [
            ("the old signature", published(&now, &sign(&before), &new)),
            ("the old build", published(&now, &sign(&now), &old)),
            ("half a build", published(&now, &sign(&now), &new[..5])),
            ("no signature yet", published(&now, &sign(&now), &new).into_iter().filter(|f| !f.0.ends_with(".sig")).collect()),
            ("no build yet", published(&now, &sign(&now), &new)[..2].to_vec()),
        ] {
            let (origin, _) = site(files);
            let phase = run_job(&[Source::Web { origin }], &signed_policy(), &exe, &UpdateJob::new());
            let Phase::Unreachable { detail } = phase else { panic!("{name}: {phase:?}") };
            assert!(detail.contains("try again later"), "{name}: {detail}");
            assert!(!staged_path(&exe).exists(), "{name}");
        }
        assert_eq!(std::fs::read(&exe).unwrap(), b"current build");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The build that runs is never downloaded again, however the site spells it.
    #[test]
    fn the_build_that_runs_is_up_to_date() {
        let dir = temp_dir();
        let exe = dir.join("poz2-client");
        std::fs::write(&exe, b"current build").unwrap();
        let build = b"a rebuild of the same sources".to_vec();
        let ours = release_json(poz2_version::POZ2_VERSION, poz2_version::POZ2_GIT_SHA, &build);
        let (origin, asked) = site(published(&ours, &test_key().sign_bytes(&ours), &build));
        let phase = run_job(&[Source::Web { origin }], &signed_policy(), &exe, &UpdateJob::new());
        assert!(matches!(phase, Phase::NoUpdate { .. }), "{phase:?}");
        assert_eq!(asked.lock().unwrap().len(), 2, "the manifest and its signature");
        // Another commit of the same sources is the same build, when the stamps say so.
        let (a, b) = ("0.94.0+aaaaaaa.t0123456789ab", "0.94.0+bbbbbbb.t0123456789ab");
        assert_eq!(super::compare_builds(a, b), Verdict::UpToDate);
        assert_eq!(super::compare_builds("0.94.0+aaaaaaa.tba9876543210", b), Verdict::Update);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn m76_manifest_signature_gates_every_unsigned_or_tampered_release() {
        let key = test_key();
        let manifest = br#"{"version":"0.77.0","commit":"abc1234","platforms":{}}"#;
        let sig = key.sign_bytes(manifest);
        let policy = signed_policy();
        assert_eq!(policy.check_manifest(manifest, Some(&sig)), Ok(Trust::Signed));
        // One byte changed: refused hard.
        let mut tampered = manifest.to_vec();
        tampered[14] = b'8';
        assert!(policy.check_manifest(&tampered, Some(&sig)).is_err());
        // No signature: refused, and the message says how to opt in.
        assert!(policy.check_manifest(manifest, None).unwrap_err().contains("allow_unsigned"));
        // A development build refuses too, unless the player opted in.
        assert!(TrustPolicy::default().check_manifest(manifest, Some(&sig)).is_err());
        let opt_in = TrustPolicy { allow_unsigned: true, ..policy };
        assert_eq!(opt_in.check_manifest(&tampered, None), Ok(Trust::Unsigned));
    }

    #[test]
    fn m76_github_release_assets_and_download_urls() {
        let json = br#"{"tag_name":"v0.77.0","assets":[
            {"name":"manifest.json","browser_download_url":"https://github.com/o/r/releases/download/v0.77.0/manifest.json","size":300},
            {"name":"manifest.json.sig","browser_download_url":"https://github.com/o/r/releases/download/v0.77.0/manifest.json.sig","size":129},
            {"name":"poz2-client-linux","browser_download_url":"http://insecure.example/poz2-client-linux","size":9}]}"#;
        let gh = GitHubRelease::parse(json).unwrap();
        assert_eq!(gh.tag_name, "v0.77.0");
        assert!(gh.asset_url("manifest.json").unwrap().ends_with("/manifest.json"));
        assert!(gh.asset_url("manifest.json.sig").is_some());
        assert_eq!(gh.asset_url("poz2-client-linux"), None, "plain http assets are refused");
        assert_eq!(gh.asset_url("missing"), None);
        let file = ReleaseFile { file: "poz2-client-linux".into(), size: 9, sha256: "a".repeat(64), url: None };
        assert_eq!(
            offer_download_url(&file, "0.77.0", "o/r").as_deref(),
            Some("https://github.com/o/r/releases/download/v0.77.0/poz2-client-linux")
        );
        let with_url = ReleaseFile { url: Some("https://mirror.example/x".into()), ..file.clone() };
        assert_eq!(offer_download_url(&with_url, "0.77.0", "o/r").as_deref(), Some("https://mirror.example/x"));
        let insecure = ReleaseFile { url: Some("http://mirror.example/x".into()), ..file };
        assert_eq!(offer_download_url(&insecure, "0.77.0", "o/r"), None);
    }

    #[test]
    fn m76_host_offer_prompt_requires_a_verified_signature() {
        let key = test_key();
        let manifest = r#"{"version":"99.0.0","commit":"abc1234","platforms":{}}"#.to_string();
        let offer = poz2_net::HostReleaseOffer {
            wire_version: "99.0.0+abc1234".into(),
            signature: key.sign_bytes(manifest.as_bytes()),
            manifest,
        };
        let prompt = host_offer_prompt(Some(&offer), &signed_policy()).unwrap();
        assert!(prompt.can_update);
        assert!(prompt.line.contains("v99.0.0 (abc1234)") && prompt.line.contains("signed"), "{}", prompt.line);
        // Tampered or unsigned: shown, but no update.
        let unsigned = poz2_net::HostReleaseOffer { signature: String::new(), ..offer.clone() };
        let prompt = host_offer_prompt(Some(&unsigned), &signed_policy()).unwrap();
        assert!(!prompt.can_update);
        assert!(prompt.line.contains("refusing"), "{}", prompt.line);
        let opt_in = TrustPolicy { allow_unsigned: true, ..signed_policy() };
        let prompt = host_offer_prompt(Some(&unsigned), &opt_in).unwrap();
        assert!(prompt.can_update && prompt.line.contains("UNSIGNED"), "{}", prompt.line);
        // A host on an older or the same version prompts nothing.
        let old = poz2_net::HostReleaseOffer { wire_version: "0.1.0+abc1234".into(), ..offer };
        assert_eq!(host_offer_prompt(Some(&old), &signed_policy()), None);
        assert_eq!(host_offer_prompt(None, &signed_policy()), None);
    }

    #[test]
    fn m76_host_offer_job_refuses_a_tampered_release_before_any_download() {
        let key = test_key();
        let manifest = format!(
            r#"{{"version":"99.0.0","commit":"abc1234","platforms":{{"linux":{{"file":"f","size":3,"sha256":"{}"}},"windows":{{"file":"f.exe","size":3,"sha256":"{}"}}}}}}"#,
            "b".repeat(64),
            "b".repeat(64)
        );
        let sig = key.sign_bytes(manifest.as_bytes());
        let tampered = poz2_net::HostReleaseOffer {
            wire_version: "99.0.0+abc1234".into(),
            manifest: manifest.replace("\"size\":3", "\"size\":4"),
            signature: sig,
        };
        let dir = temp_dir();
        let exe = dir.join("poz2-client");
        std::fs::write(&exe, b"current").unwrap();
        let job = UpdateJob::new();
        let phase = run_host_offer(&tampered, &signed_policy(), "linux", &exe, &job);
        assert!(matches!(phase, Phase::Failed { .. }), "{phase:?}");
        assert!(!staged_path(&exe).exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn m76_signed_install_keeps_the_manifest_for_hosting() {
        let dir = temp_dir();
        let keep = InstalledRelease { manifest: "{\"version\":\"0.77.0\",\"commit\":\"abc1234\"}".into(), signature: "ab".repeat(64) };
        keep.save(&dir).unwrap();
        let release = dir.join("release");
        assert_eq!(std::fs::read_to_string(release.join("manifest.json")).unwrap(), keep.manifest);
        assert_eq!(std::fs::read_to_string(release.join("manifest.json.sig")).unwrap().trim(), keep.signature);
        let offer = poz2_net::release_sync::offer_from_dir(&release, "0.77.0+abc1234").unwrap();
        assert_eq!(offer.signature, keep.signature);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn m67_overlay_text_follows_the_job() {
        let job = Arc::new(UpdateJob::new());
        let mut updater = Updater {
            config: Some(UpdateConfig::parse(r#"{"url":"https://x.example","token":"t"}"#).unwrap()),
            exe: Some(PathBuf::from("/nonexistent/poz2-client")),
            job: Some(job.clone()),
            ..Updater::default()
        };
        assert!(updater.view().is_none(), "the check at a launch is quiet");
        updater.manual = true;
        assert_eq!(updater.view().unwrap().title, "CHECKING FOR UPDATES");
        updater.manual = false;
        job.set(Phase::Downloading {
            label: "v0.67.0 (abc1234)".to_string(),
        });
        assert_eq!(updater.view().unwrap().detail, "Starting the download...");
        job.progress.total.store(25_270_682, Ordering::Relaxed);
        job.progress.done.store(13_002_342, Ordering::Relaxed);
        let v = updater.view().unwrap();
        assert_eq!(v.title, "UPDATE AVAILABLE \u{b7} v0.67.0");
        assert_eq!(v.detail, "51%  \u{b7}  12.4 of 24.1 MB");
        assert!((v.progress.unwrap() - 0.5145).abs() < 0.01);
        assert_eq!((v.go, v.button), (None, Some("SKIP")));
        // Nothing restarts before the player says so.
        job.set(Phase::Ready { label: "v0.67.0 (abc1234)".into(), staged: PathBuf::new(), sha256: String::new(), keep: None });
        let v = updater.view().unwrap();
        assert_eq!((v.title.as_str(), v.go, v.button), ("UPDATE READY \u{b7} v0.67.0", Some("RESTART TO APPLY"), Some("LATER")));
        updater.dismissed = true;
        assert!(updater.view().is_none());
        updater.start(true);
        let v = updater.view().unwrap();
        assert_eq!((v.detail.as_str(), v.go), ("Restarting...", None), "the lobby's Update & Restart needs no second download");
        updater.restart = false;
        // A launch check that finds nothing stays silent; a lobby check says so.
        job.set(Phase::NoUpdate {
            detail: "newest".to_string(),
        });
        assert!(updater.view().is_none());
        updater.manual = true;
        assert_eq!(updater.view().unwrap().button, Some("CLOSE"));
        job.set(Phase::Failed {
            detail: "the download is damaged".to_string(),
        });
        updater.manual = false;
        let v = updater.view().unwrap();
        assert!(v.title.contains("FAILED") && v.detail.contains("damaged"), "{v:?}");
        assert_eq!(v.button, Some("CLOSE"));
        updater.dismissed = true;
        assert!(updater.view().is_none());
    }

    /// A build that waits is installed on the menu only, only while it is the one that was
    /// verified, and a try that failed does not stand in the way of the next.
    #[test]
    fn a_waiting_build_is_looked_at_again_before_it_goes_in() {
        let dir = temp_dir();
        let exe = dir.join("poz2-client");
        std::fs::write(&exe, b"current build").unwrap();
        let staged = staged_path(&exe);
        let mut app = crate::ui_chrome_tests::ui_app(1280.0, 720.0);
        app.insert_resource(crate::lobby::LobbyState::new(Vec::new(), "maps/test.sgb", true)).init_resource::<Updater>();
        app.add_message::<AppExit>();
        add_updater_systems(&mut app);
        app.update();
        let ready = |app: &mut App| {
            let job = UpdateJob::new();
            job.set(Phase::Ready { label: "v9".into(), staged: staged.clone(), sha256: sha_hex(b"the next build"), keep: None });
            let mut updater = app.world_mut().resource_mut::<Updater>();
            *updater = Updater { exe: Some(exe.clone()), job: Some(Arc::new(job)), restart: true, ..Updater::default() };
        };
        // In a match nothing happens, and the player is asked again afterwards.
        std::fs::write(&staged, b"the next build").unwrap();
        ready(&mut app);
        app.world_mut().resource_mut::<crate::lobby::LobbyState>().open = false;
        app.update();
        app.world_mut().resource_mut::<crate::lobby::LobbyState>().open = true;
        app.update();
        assert_eq!(std::fs::read(&exe).unwrap(), b"current build");
        assert_eq!(app.world().resource::<Updater>().view().unwrap().go, Some("RESTART TO APPLY"));
        // Half of what another copy of the game downloads there.
        for _ in 0..2 {
            std::fs::write(&staged, b"the ne").unwrap();
            ready(&mut app);
            app.update();
            assert_eq!(std::fs::read(&exe).unwrap(), b"current build");
            assert!(staged.exists(), "it is not ours");
            let updater = app.world().resource::<Updater>();
            let view = updater.view().unwrap();
            assert!(view.detail.contains("Nothing was changed") && view.button == Some("CLOSE"), "{view:?}");
            assert!(!updater.restart && !updater.is_ready(), "the next try downloads again");
        }
        assert!(app.world().resource::<Messages<AppExit>>().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_speed_follows_the_download() {
        let start = Instant::now();
        let at = |half_seconds: u32| start + Speed::EVERY * half_seconds;
        let mut speed = Speed::default();
        assert!(speed.is_due(start));
        speed.count(start, 1_000);
        assert_eq!(speed.rate, 0.0, "one count is no speed");
        assert!(!speed.is_due(start + Speed::EVERY / 2) && speed.is_due(at(1)));
        for i in 1..=20 {
            speed.count(at(i), 1_000 + u64::from(i) * 1_048_576);
        }
        assert!((speed.rate / 1_048_576.0 - 2.0).abs() < 0.01, "{speed:?}");
        for i in 21..=40 {
            speed.count(at(i), 1_000 + 20 * 1_048_576);
        }
        assert!(speed.rate < 1_000.0, "it stands: {speed:?}");
        // The next source starts from nothing.
        speed.count(at(41), 10);
        assert_eq!(speed.rate, 0.0);
    }

    /// The banner in every window and theme: in the middle, all of it readable, and nothing
    /// around it is covered. A match has it out of its way.
    #[test]
    fn the_banner_leaves_the_menu_alone() {
        use crate::ui_chrome_tests::{cut_texts, rect_of, ui_app, with};
        for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0)] {
            let mut app = ui_app(w, h);
            app.insert_resource(crate::lobby::LobbyState::new(Vec::new(), "maps/test.sgb", true)).init_resource::<Updater>();
            app.add_message::<AppExit>().add_plugins(crate::ui_theme::UiThemePlugin);
            add_updater_systems(&mut app);
            for ready in [false, true] {
                stage_update_demo(&mut app.world_mut().resource_mut::<Updater>(), ready);
                for _ in 0..4 {
                    app.update();
                }
                assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
                let root = with::<UpdateOverlayRoot>(&mut app)[0];
                assert_eq!(app.world().get::<FocusPolicy>(root), Some(&FocusPolicy::Pass));
                let plate = app.world().get::<Children>(root).unwrap()[0];
                let plate = rect_of(app.world(), plate).expect("the banner");
                assert!((plate.center().x - rect_of(app.world(), root).unwrap().center().x).abs() < 1.0, "{w}x{h}: {plate:?}");
                assert!(plate.height() < 100.0, "{w}x{h}: {plate:?}");
                let texts = with::<Text>(&mut app).into_iter().filter_map(|e| rect_of(app.world(), e)).collect::<Vec<_>>();
                assert!(texts.iter().all(|t| plate.contains(t.min) && plate.contains(t.max)), "{w}x{h}: {texts:?} in {plate:?}");
                let go = with::<UpdateOverlayGo>(&mut app)[0];
                assert_eq!(rect_of(app.world(), go).is_some(), ready);
            }
            let go = with::<UpdateOverlayGo>(&mut app)[0];
            app.world_mut().entity_mut(go).insert(Interaction::Pressed);
            app.world_mut().run_schedule(Update);
            assert!(app.world().resource::<Updater>().restart, "the player has said so");
            app.world_mut().resource_mut::<crate::lobby::LobbyState>().open = false;
            app.world_mut().run_schedule(Update);
            let root = with::<UpdateOverlayRoot>(&mut app)[0];
            assert_eq!(app.world().get::<Node>(root).unwrap().display, Display::None);
        }
    }
}
