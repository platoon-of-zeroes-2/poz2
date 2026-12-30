//! Client release distribution (Milestone 67).
//!
//! Friends' clients check for a newer build on launch. Three token-gated endpoints serve it:
//!
//! - `GET /api/update/manifest`: `<releases-dir>/manifest.json`
//! - `GET /api/update/download/{windows|linux}`: the file the manifest names for that
//!   platform
//! - `GET /api/update/signature` (Milestone 76): `manifest.json.sig`, the manifest's
//!   Ed25519 signature, when `scripts/publish-release.sh` signed the release
//!
//! They answer only a request whose `X-POZ2-Update-Token` header equals the token in
//! `--update-token-file` (compared in constant time). Every other case (feature off,
//! header missing or wrong, unknown platform, unknown method, file missing) answers the
//! exact `404` an unknown path answers, so a scanner cannot tell the endpoints exist.
//! The public pages link to none of this.
//!
//! The same releases are public under `/download/`, without a token:
//!
//! - `GET /download/{windows|linux}`: the build, for browsers and the updater
//! - `GET /download/manifest.json` and `GET /download/manifest.json.sig` (PT-10): the manifest
//!   and its signature, so a client downloaded from the site updates from it as well. What a
//!   client trusts is the signature, never the address
//!
//! Manifest format (written by `scripts/publish-release.sh`):
//!
//! ```json
//! {
//!   "version": "0.66.0",
//!   "commit": "abc1234",
//!   "platforms": {
//!     "linux":   { "file": "poz2-client-linux",       "size": 123, "sha256": "…" },
//!     "windows": { "file": "poz2-client-windows.exe", "size": 456, "sha256": "…" }
//!   }
//! }
//! ```

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::task::{Context, Poll};

use anyhow::{Context as _, Result, bail};
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, HeaderValue, Method, header};
use axum::response::Response;
use http_body::{Frame, SizeHint};
use tokio::sync::mpsc;

/// Request header that carries the update token.
pub const TOKEN_HEADER: &str = "x-poz2-update-token";
/// Legacy header accepted for backwards compatibility with pre-rebrand clients.
const LEGACY_TOKEN_HEADER: &str = "x-opencoh2-update-token";

/// Largest manifest the server reads, in bytes.
const MAX_MANIFEST_BYTES: u64 = 64 * 1024;

/// Largest signature file read: 128 hex digits and a line ending, with room to spare.
const MAX_SIGNATURE_BYTES: u64 = 1024;

/// Longest version the homepage shows, in bytes.
const MAX_VERSION_BYTES: usize = 64;

/// Read size of a streamed download.
const CHUNK: usize = 64 * 1024;

/// Where releases live and the secret that unlocks them.
#[derive(Clone)]
pub struct UpdateConfig {
    releases_dir: PathBuf,
    token: String,
}

impl std::fmt::Debug for UpdateConfig {
    // Never print the token.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpdateConfig")
            .field("releases_dir", &self.releases_dir)
            .field("token", &"<redacted>")
            .finish()
    }
}

impl UpdateConfig {
    /// A config from a token already in memory (tests). The token is trimmed; an empty
    /// or too-short token is refused.
    pub fn new(releases_dir: impl Into<PathBuf>, token: &str) -> Result<Self> {
        let token = token.trim();
        if token.len() < 16 {
            bail!("update token must be at least 16 characters");
        }
        if token.chars().any(|c| !c.is_ascii_graphic()) {
            bail!("update token must be printable ASCII without spaces");
        }
        Ok(UpdateConfig {
            releases_dir: releases_dir.into(),
            token: token.to_string(),
        })
    }

    /// Read the token from `token_file` (trimmed). Errors never contain the token.
    pub fn from_files(releases_dir: &Path, token_file: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(token_file)
            .with_context(|| format!("reading update token file {}", token_file.display()))?;
        UpdateConfig::new(releases_dir, &raw)
            .with_context(|| format!("update token file {}", token_file.display()))
    }

    pub fn releases_dir(&self) -> &Path {
        &self.releases_dir
    }

    /// Whether the request carries the right token.
    pub fn authorized(&self, headers: &HeaderMap) -> bool {
        // Exactly one header value on either the primary or legacy header; anything else is a miss.
        let mut primary = headers.get_all(TOKEN_HEADER).iter();
        let mut legacy = headers.get_all(LEGACY_TOKEN_HEADER).iter();
        let val = match (primary.next(), primary.next(), legacy.next(), legacy.next()) {
            (Some(v), None, None, None) | (None, None, Some(v), None) => v,
            _ => return false,
        };
        constant_time_eq(val.as_bytes(), self.token.as_bytes())
    }

    /// Whether the request carries the token in one of the usual headers or as
    /// `Authorization: Bearer <token>`, for the maintainers' statistics.
    pub fn authorized_or_bearer(&self, headers: &HeaderMap) -> bool {
        let mut bearer = headers.get_all(header::AUTHORIZATION).iter();
        match (bearer.next(), bearer.next()) {
            (None, _) => self.authorized(headers),
            (Some(value), None) => value
                .as_bytes()
                .strip_prefix(b"Bearer ")
                .is_some_and(|token| constant_time_eq(token, self.token.as_bytes())),
            _ => false,
        }
    }
}

/// Byte comparison whose time depends only on the longer input's length, never on where
/// the first difference is.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let n = a.len().max(b.len());
    let mut diff: usize = a.len() ^ b.len();
    for i in 0..n {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        diff |= usize::from(x ^ y);
    }
    std::hint::black_box(diff) == 0
}

/// The two platforms a client can ask for. Strict: any other spelling is unknown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Windows,
    Linux,
}

impl Platform {
    pub fn parse(s: &str) -> Option<Platform> {
        match s {
            "windows" => Some(Platform::Windows),
            "linux" => Some(Platform::Linux),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Platform::Windows => "windows",
            Platform::Linux => "linux",
        }
    }
}

/// A release file name is a plain base name: letters, digits, `.`, `_`, `-`; no
/// separators, no `..`, no leading dot.
pub fn is_plain_basename(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Whether the method may read an update endpoint.
pub fn readable_method(m: &Method) -> bool {
    m == Method::GET || m == Method::HEAD
}

/// Read `manifest.json` (bounded) and check it parses as a JSON object.
pub fn read_manifest(cfg: &UpdateConfig) -> std::io::Result<Option<Vec<u8>>> {
    let path = cfg.releases_dir.join("manifest.json");
    let Some(file) = open_regular(&path)? else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    file.take(MAX_MANIFEST_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_MANIFEST_BYTES {
        eprintln!("poz2-web: update manifest is larger than {MAX_MANIFEST_BYTES} bytes");
        return Ok(None);
    }
    match serde_json::from_slice::<serde_json::Value>(&bytes) {
        Ok(v) if v.is_object() => Ok(Some(bytes)),
        _ => {
            eprintln!("poz2-web: update manifest is not a JSON object");
            Ok(None)
        }
    }
}

/// Summary of a single downloadable platform build read from `manifest.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadMeta {
    pub size: u64,
    pub sha256: Option<String>,
}

/// Public release summary for the homepage: version plus available Windows / Linux downloads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveRelease {
    pub version: String,
    pub windows: Option<DownloadMeta>,
    pub linux: Option<DownloadMeta>,
}

fn platform_meta(cfg: &UpdateConfig, manifest: &serde_json::Value, platform: Platform) -> Option<DownloadMeta> {
    let entry = manifest.get("platforms")?.get(platform.as_str())?;
    let name = entry.get("file")?.as_str()?;
    if !is_plain_basename(name) {
        return None;
    }
    let meta = std::fs::symlink_metadata(cfg.releases_dir.join(name)).ok()?;
    if !meta.file_type().is_file() {
        return None;
    }
    let sha256 = entry
        .get("sha256")
        .and_then(|s| s.as_str())
        .map(str::trim)
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(|s| s.to_ascii_lowercase());
    Some(DownloadMeta { size: meta.len(), sha256 })
}

/// Public release summary read from `manifest.json` for the homepage.
/// `None` when there is no valid version. Never logs, since anyone can load `/`.
pub fn live_release(cfg: &UpdateConfig) -> Option<LiveRelease> {
    let file = open_regular(&cfg.releases_dir.join("manifest.json")).ok()??;
    let mut bytes = Vec::new();
    file.take(MAX_MANIFEST_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_MANIFEST_BYTES {
        return None;
    }
    let manifest: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let version = manifest.get("version")?.as_str()?.trim();
    let version = version.strip_prefix('v').unwrap_or(version);
    let fit = !version.is_empty() && version.len() <= MAX_VERSION_BYTES && !version.contains(char::is_control);
    if !fit {
        return None;
    }
    let windows = platform_meta(cfg, &manifest, Platform::Windows);
    let linux = platform_meta(cfg, &manifest, Platform::Linux);
    Some(LiveRelease { version: version.to_string(), windows, linux })
}

/// The version `manifest.json` names, for the homepage: trimmed, without a leading `v`.
/// `None` when there is no such text, for whatever reason. It says nothing in the log, as
/// anybody can ask for the homepage. The text is not HTML-safe.
pub fn live_version(cfg: &UpdateConfig) -> Option<String> {
    live_release(cfg).map(|r| r.version)
}

/// Clean browser download filename for a public release download (`Content-Disposition`).
pub fn public_filename(version: Option<&str>, platform: Platform) -> String {
    let safe_ver = version.and_then(|v| {
        let v = v.trim().strip_prefix('v').unwrap_or(v.trim());
        (!v.is_empty()
            && v.len() <= 32
            && v.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')))
            .then_some(v)
    });
    match (safe_ver, platform) {
        (Some(v), Platform::Windows) => format!("poz2-client-v{v}-windows.exe"),
        (None, Platform::Windows) => "poz2-client-windows.exe".to_string(),
        (Some(v), Platform::Linux) => format!("poz2-client-v{v}-linux"),
        (None, Platform::Linux) => "poz2-client-linux".to_string(),
    }
}

/// A build for a public browser download.
pub struct PublicRelease {
    pub file: File,
    /// Its exact length.
    pub len: u64,
    /// A clean name to save it under.
    pub filename: String,
    pub version: Option<String>,
}

/// Open the release file for `platform` for a public browser download.
pub fn open_public_release(
    cfg: &UpdateConfig,
    platform: Platform,
) -> std::io::Result<Option<PublicRelease>> {
    let Some((file, len)) = open_release(cfg, platform)? else {
        return Ok(None);
    };
    let version = live_version(cfg);
    let filename = public_filename(version.as_deref(), platform);
    Ok(Some(PublicRelease { file, len, filename, version }))
}

/// Milestone 76: `<releases-dir>/manifest.json.sig` when it holds a well-formed Ed25519
/// signature (128 hex digits), trimmed. `None` when there is none.
pub fn read_signature(cfg: &UpdateConfig) -> std::io::Result<Option<String>> {
    let path = cfg.releases_dir.join("manifest.json.sig");
    let Some(file) = open_regular(&path)? else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    file.take(MAX_SIGNATURE_BYTES + 1).read_to_end(&mut bytes)?;
    let sig = std::str::from_utf8(&bytes)
        .ok()
        .filter(|_| bytes.len() as u64 <= MAX_SIGNATURE_BYTES)
        .map(str::trim)
        .filter(|sig| poz2_version::release::parse_hex_64(sig).is_some());
    if sig.is_none() {
        eprintln!("poz2-web: manifest.json.sig is not an Ed25519 signature; not serving it");
    }
    Ok(sig.map(str::to_string))
}

/// The release file for `platform`, opened, with its exact length.
pub fn open_release(cfg: &UpdateConfig, platform: Platform) -> std::io::Result<Option<(File, u64)>> {
    let Some(manifest) = read_manifest(cfg)? else {
        return Ok(None);
    };
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(&manifest) else {
        return Ok(None);
    };
    let Some(name) = v["platforms"][platform.as_str()]["file"].as_str() else {
        return Ok(None);
    };
    if !is_plain_basename(name) {
        eprintln!(
            "poz2-web: update manifest names an unsafe {} file; refusing",
            platform.as_str()
        );
        return Ok(None);
    }
    let path = cfg.releases_dir.join(name);
    let Some(file) = open_regular(&path)? else {
        return Ok(None);
    };
    let len = file.metadata()?.len();
    Ok(Some((file, len)))
}

/// Open `path` only if it is a regular file (not a symlink, not a folder). A file that a
/// publish swaps out between the check and the open is a miss, like one never there.
pub(crate) fn open_regular(path: &Path) -> std::io::Result<Option<File>> {
    let opened = std::fs::symlink_metadata(path).and_then(|m| {
        if !m.file_type().is_file() {
            return Ok(None);
        }
        let file = File::open(path)?;
        Ok(file.metadata()?.is_file().then_some(file))
    });
    match opened {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        other => other,
    }
}

/// A response body that streams `len` bytes of `file` from a blocking reader thread.
pub fn stream_file(file: File, len: u64) -> Body {
    stream_file_then(file, len, || {})
}

/// [`stream_file`], with a call to `done` once the last byte is on its way. Whoever gives up
/// before that, or asked with `HEAD`, never gets there.
pub fn stream_file_then(file: File, len: u64, done: impl FnOnce() + Send + 'static) -> Body {
    let (tx, rx) = mpsc::channel::<std::io::Result<Bytes>>(4);
    tokio::task::spawn_blocking(move || {
        let mut file = file.take(len);
        let mut sent: u64 = 0;
        loop {
            let mut buf = vec![0u8; CHUNK];
            match file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    buf.truncate(n);
                    sent += n as u64;
                    if tx.blocking_send(Ok(Bytes::from(buf))).is_err() {
                        return; // client went away
                    }
                }
                Err(e) => {
                    let _ = tx.blocking_send(Err(e));
                    return;
                }
            }
        }
        if sent != len {
            let _ = tx.blocking_send(Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "release file shrank while streaming",
            )));
        }
    });
    Body::new(FileBody { rx, len, left: len, done: Some(Box::new(done)) })
}

struct FileBody {
    rx: mpsc::Receiver<std::io::Result<Bytes>>,
    len: u64,
    /// Bytes still to come.
    left: u64,
    done: Option<Box<dyn FnOnce() + Send>>,
}

impl http_body::Body for FileBody {
    type Data = Bytes;
    type Error = std::io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, std::io::Error>>> {
        let next = self.rx.poll_recv(cx);
        if let Poll::Ready(Some(Ok(bytes))) = &next {
            self.left = self.left.saturating_sub(bytes.len() as u64);
            // Not at the end of the stream: with a known length nobody asks for more.
            if self.left == 0
                && let Some(done) = self.done.take()
            {
                done();
            }
        }
        next.map(|opt| opt.map(|res| res.map(Frame::data)))
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.len)
    }
}

/// Headers every update answer carries.
pub fn no_store(res: &mut Response) {
    let h = res.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m67_constant_time_eq_matches_only_identical_tokens() {
        assert!(constant_time_eq(b"abcdefgh12345678", b"abcdefgh12345678"));
        assert!(!constant_time_eq(b"abcdefgh12345678", b"abcdefgh12345679"));
        assert!(!constant_time_eq(b"abcdefgh12345678", b"abcdefgh1234567"));
        assert!(!constant_time_eq(b"", b"x"));
        assert!(constant_time_eq(b"", b""));
    }

    #[test]
    fn m67_platform_parse_is_strict() {
        assert_eq!(Platform::parse("windows"), Some(Platform::Windows));
        assert_eq!(Platform::parse("linux"), Some(Platform::Linux));
        for bad in ["Windows", "macos", "linux ", "../etc/passwd", "", "win"] {
            assert_eq!(Platform::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn m67_release_names_must_be_plain_basenames() {
        assert!(is_plain_basename("poz2-client-0.66.0-abc1234-linux"));
        assert!(is_plain_basename("poz2-client.exe"));
        for bad in [
            "",
            "../passwd",
            "a/b",
            "a\\b",
            "..",
            ".hidden",
            "x..y",
            "/etc/passwd",
            "name with space",
            "nul\0",
        ] {
            assert!(!is_plain_basename(bad), "{bad:?}");
        }
    }

    #[test]
    fn m67_short_or_blank_tokens_are_refused_and_debug_redacts() {
        assert!(UpdateConfig::new("/tmp", "  short \n").is_err());
        assert!(UpdateConfig::new("/tmp", "has a space in the middle!!").is_err());
        let cfg = UpdateConfig::new("/tmp", "  0123456789abcdef0123  \n").unwrap();
        let dbg = format!("{cfg:?}");
        assert!(!dbg.contains("0123456789abcdef"), "{dbg}");
        let mut h = HeaderMap::new();
        h.insert(TOKEN_HEADER, HeaderValue::from_static("0123456789abcdef0123"));
        assert!(cfg.authorized(&h));
        h.append(TOKEN_HEADER, HeaderValue::from_static("0123456789abcdef0123"));
        assert!(!cfg.authorized(&h), "two header values are a miss");
    }
}
