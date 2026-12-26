//! HTTP side: the pages, the public report API, attachment serving and the leaderboards.
//!
//! Public endpoints only read reports or add one. There is deliberately no endpoint that
//! changes or deletes a report: triage happens through the CLI on the host.

use std::collections::HashMap;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::{
    ConnectInfo, DefaultBodyLimit, FromRequest, Multipart, Path, Query, Request, State,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use serde::Deserialize;
use serde_json::json;

use crate::ladder::{self, Ladder, Mode};
use crate::ratelimit::{Limits, RateLimiter, Refusal};
use crate::store::{NewFile, NewReport, Status, Store};
use crate::update::{self, Platform, UpdateConfig};
use crate::validate::{
    self, ARMIES, CATEGORIES, FileKind, MAX_FILES, MAX_IMAGE_BYTES, SEVERITIES, clean_text,
};

const INDEX_HTML: &str = include_str!("assets/index.html");
const APP_CSS: &str = include_str!("assets/app.css");
const APP_JS: &str = include_str!("assets/app.js");
const LADDER_HTML: &str = include_str!("assets/ladder.html");
const LADDER_JS: &str = include_str!("assets/ladder.js");

/// Content-Security-Policy of the page: everything from this origin, nothing inline.
const PAGE_CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
img-src 'self' blob: data:; connect-src 'self'; form-action 'self'; base-uri 'none'; \
frame-ancestors 'none'";

/// Longest form field name, in bytes. Names come back in error messages.
const MAX_FIELD_NAME: usize = 64;
/// Largest text field, in bytes.
const MAX_TEXT_FIELD: usize = 64 * 1024;

#[derive(Clone, Copy, Debug)]
pub struct AppConfig {
    pub limits: Limits,
    /// How often one address may ask for leaderboards and matches.
    pub reading: Limits,
    /// Largest accepted request body (larger answers 413).
    pub max_body_bytes: usize,
    /// How long a report may take to arrive (longer answers 408), so a client that trickles
    /// bytes cannot hold uploads in memory for ever.
    pub body_timeout: Duration,
}

impl Default for AppConfig {
    fn default() -> Self {
        AppConfig {
            limits: Limits::default(),
            reading: Limits::reading(),
            max_body_bytes: 20 * 1024 * 1024,
            body_timeout: Duration::from_secs(120),
        }
    }
}

struct AppState {
    store: Arc<Store>,
    limiter: Mutex<RateLimiter>,
    cfg: AppConfig,
    /// Token-gated client releases (Milestone 67); `None` answers 404 everywhere.
    updates: Option<UpdateConfig>,
    /// The leaderboards; `None` answers 404.
    ladder: Option<Arc<Ladder>>,
    readers: Mutex<RateLimiter>,
}

type Shared = Arc<AppState>;

/// The site's routes, with client release distribution off.
pub fn router(store: Store, cfg: AppConfig) -> Router {
    router_with_updates(store, cfg, None)
}

/// The site's routes; `updates` turns on the token-gated `/api/update/*` endpoints.
pub fn router_with_updates(store: Store, cfg: AppConfig, updates: Option<UpdateConfig>) -> Router {
    site(store, cfg, updates, None)
}

/// The whole site; `ladder` turns on the leaderboards.
pub fn site(store: Store, cfg: AppConfig, updates: Option<UpdateConfig>, ladder: Option<Ladder>) -> Router {
    let state = Arc::new(AppState {
        store: Arc::new(store),
        limiter: Mutex::new(RateLimiter::new(cfg.limits)),
        cfg,
        updates,
        ladder: ladder.map(Arc::new),
        readers: Mutex::new(RateLimiter::new(cfg.reading)),
    });
    Router::new()
        .route("/", get(index))
        .route(
            "/app.css",
            get(|| async { asset(APP_CSS, "text/css; charset=utf-8") }),
        )
        .route(
            "/app.js",
            get(|| async { asset(APP_JS, "text/javascript; charset=utf-8") }),
        )
        .route("/healthz", get(healthz))
        .route("/api/reports", get(list_reports).post(submit))
        .route("/api/reports/{id}", get(get_report))
        .route("/attachments/{id}/{filename}", get(attachment))
        .route("/ladder", get(ladder_page))
        .route(
            "/ladder.js",
            get(|| async { asset(LADDER_JS, "text/javascript; charset=utf-8") }),
        )
        .route("/api/ladder", get(ladder_board))
        .route("/api/ladder/player", get(ladder_player))
        .route("/api/matches", get(ladder_matches))
        // `any`, not `get`: a POST must answer the same 404 as an unknown path, not 405.
        .route("/api/update/manifest", any(update_manifest))
        .route("/api/update/signature", any(update_signature))
        .route("/api/update/download/{platform}", any(update_download))
        .fallback(|| async { not_found() })
        .layer(DefaultBodyLimit::max(cfg.max_body_bytes))
        .layer(axum::middleware::map_response(security_headers))
        .with_state(state)
}

/// Serve until SIGINT or SIGTERM.
pub async fn serve(
    bind: SocketAddr,
    store: Store,
    cfg: AppConfig,
    updates: Option<UpdateConfig>,
    ladder: Option<Ladder>,
) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind(bind).await?;
    eprintln!(
        "poz2-web: listening on {bind}, data in {}",
        store.root().display()
    );
    if let Some(u) = &updates {
        // The token itself is never printed.
        eprintln!(
            "poz2-web: client releases enabled from {}",
            u.releases_dir().display()
        );
    }
    axum::serve(
        listener,
        site(store, cfg, updates, ladder)
            .into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    // SIGTERM (systemd stop) exists only on Unix; elsewhere Ctrl+C alone stops the server.
    #[cfg(unix)]
    let term = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! { _ = ctrl_c => {}, _ = term => {} }
    eprintln!("poz2-web: shutting down");
}

async fn security_headers(mut res: Response) -> Response {
    let h = res.headers_mut();
    let defaults: [(HeaderName, &str); 4] = [
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::X_FRAME_OPTIONS, "DENY"),
        (
            HeaderName::from_static("permissions-policy"),
            "camera=(), microphone=(), geolocation=()",
        ),
    ];
    for (name, value) in defaults {
        h.entry(name).or_insert(HeaderValue::from_static(value));
    }
    res
}

fn error(status: StatusCode, msg: impl Into<String>) -> Response {
    let mut res = (
        status,
        axum::Json(json!({ "ok": false, "error": msg.into() })),
    )
        .into_response();
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

/// The one 404 every unknown path, and every refused update request, answers.
fn not_found() -> Response {
    error(StatusCode::NOT_FOUND, "not found")
}

/// The update config, if the request may read releases: feature on, GET or HEAD, right
/// token. `None` means answer [`not_found`].
fn update_gate<'a>(st: &'a AppState, method: &Method, headers: &HeaderMap) -> Option<&'a UpdateConfig> {
    let cfg = st.updates.as_ref()?;
    (update::readable_method(method) && cfg.authorized(headers)).then_some(cfg)
}

async fn update_manifest(State(st): State<Shared>, method: Method, headers: HeaderMap) -> Response {
    let Some(cfg) = update_gate(&st, &method, &headers).cloned() else {
        return not_found();
    };
    match blocking(move || update::read_manifest(&cfg)).await {
        Ok(Some(bytes)) => {
            let mut res = bytes.into_response();
            res.headers_mut()
                .insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
            update::no_store(&mut res);
            res
        }
        Ok(None) => not_found(),
        Err(res) => res,
    }
}

/// Milestone 76: `manifest.json.sig`, the manifest's Ed25519 signature, when the release
/// folder has one (same gate and same 404 as the manifest).
async fn update_signature(State(st): State<Shared>, method: Method, headers: HeaderMap) -> Response {
    let Some(cfg) = update_gate(&st, &method, &headers).cloned() else {
        return not_found();
    };
    match blocking(move || update::read_signature(&cfg)).await {
        Ok(Some(text)) => {
            let mut res = text.into_response();
            res.headers_mut()
                .insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=utf-8"));
            update::no_store(&mut res);
            res
        }
        Ok(None) => not_found(),
        Err(res) => res,
    }
}

async fn update_download(
    State(st): State<Shared>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    let Some(cfg) = update_gate(&st, &method, &headers).cloned() else {
        return not_found();
    };
    // Read the raw path segment, so a bad percent-encoding is a 404 like any other miss
    // (a `Path` extractor would answer 400 before the token is even looked at).
    let Some(platform) = uri
        .path()
        .strip_prefix("/api/update/download/")
        .and_then(Platform::parse)
    else {
        return not_found();
    };
    let (file, len) = match blocking(move || update::open_release(&cfg, platform)).await {
        Ok(Some(v)) => v,
        Ok(None) => return not_found(),
        Err(res) => return res,
    };
    let mut res = Response::new(update::stream_file(file, len));
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    h.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment"),
    );
    update::no_store(&mut res);
    res
}

fn json_no_store(value: serde_json::Value) -> Response {
    let mut res = axum::Json(value).into_response();
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

fn asset(body: &'static str, content_type: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body,
    )
        .into_response()
}

async fn index() -> Response {
    page(INDEX_HTML)
}

fn page(html: &'static str) -> Response {
    let mut res = asset(html, "text/html; charset=utf-8");
    res.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(PAGE_CSP),
    );
    res
}

async fn ladder_page(State(st): State<Shared>) -> Response {
    if st.ladder.is_some() { page(LADDER_HTML) } else { not_found() }
}

#[derive(Deserialize)]
struct LadderQuery {
    mode: Option<String>,
    faction: Option<String>,
    search: Option<String>,
    name: Option<String>,
    limit: Option<usize>,
}

impl LadderQuery {
    fn mode(&self) -> Result<Option<Mode>, Response> {
        match self.mode.as_deref() {
            None | Some("") => Ok(None),
            Some(text) => Mode::parse(text)
                .map(Some)
                .ok_or_else(|| error(StatusCode::BAD_REQUEST, "mode is 1v1, 2v2, 3v3 or 4v4")),
        }
    }

    fn faction(&self) -> Result<Option<&'static str>, Response> {
        match self.faction.as_deref() {
            None | Some("") => Ok(None),
            Some(text) => ladder::army(text)
                .map(Some)
                .ok_or_else(|| error(StatusCode::BAD_REQUEST, "no such army")),
        }
    }
}

/// The ladder, if there is one and this address has not asked too often. A request that came
/// in without a peer address (tests) counts by its headers alone.
#[allow(clippy::result_large_err, reason = "the error is the answer")]
fn reading(st: &AppState, headers: &HeaderMap, peer: Option<SocketAddr>) -> Result<Arc<Ladder>, Response> {
    let ladder = st.ladder.clone().ok_or_else(not_found)?;
    let ip = client_ip(headers, peer);
    let asked = st.readers.lock().unwrap_or_else(|e| e.into_inner()).attempt(ip, Instant::now());
    asked.map_err(|r| refused(&r, "too many requests; try again in a minute"))?;
    Ok(ladder)
}

type Peer = Option<axum::Extension<ConnectInfo<SocketAddr>>>;

async fn ladder_board(State(st): State<Shared>, headers: HeaderMap, peer: Peer, Query(q): Query<LadderQuery>) -> Response {
    let answer = async {
        let ladder = reading(&st, &headers, peer.map(|p| p.0.0))?;
        let (mode, faction) = (q.mode()?.unwrap_or(Mode::OneVOne), q.faction()?);
        let search: String = q.search.unwrap_or_default().chars().take(ladder::MAX_NAME).collect();
        let limit = q.limit.unwrap_or(ladder::MAX_ROWS);
        let rows = blocking(move || ladder.board(mode, faction, &search, limit)).await?;
        Ok(json_no_store(json!({ "mode": mode, "faction": faction, "rows": rows })))
    };
    answer.await.unwrap_or_else(|res: Response| res)
}

async fn ladder_player(State(st): State<Shared>, headers: HeaderMap, peer: Peer, Query(q): Query<LadderQuery>) -> Response {
    let answer = async {
        let ladder = reading(&st, &headers, peer.map(|p| p.0.0))?;
        let name: String = q.name.unwrap_or_default().trim().chars().take(ladder::MAX_NAME).collect();
        if name.is_empty() {
            return Err(error(StatusCode::BAD_REQUEST, "name is missing"));
        }
        let limit = q.limit.unwrap_or(20);
        let found = blocking(move || Ok((ladder.player(&name)?, ladder.matches(Some(&name), None, limit)?)));
        let (ratings, matches) = found.await?;
        Ok(json_no_store(json!({ "ratings": ratings, "matches": matches })))
    };
    answer.await.unwrap_or_else(|res: Response| res)
}

async fn ladder_matches(State(st): State<Shared>, headers: HeaderMap, peer: Peer, Query(q): Query<LadderQuery>) -> Response {
    let answer = async {
        let ladder = reading(&st, &headers, peer.map(|p| p.0.0))?;
        let (mode, limit) = (q.mode()?, q.limit.unwrap_or(20));
        let name = q.name.filter(|n| !n.trim().is_empty());
        let matches = blocking(move || ladder.matches(name.as_deref(), mode, limit)).await?;
        Ok(json_no_store(json!({ "matches": matches })))
    };
    answer.await.unwrap_or_else(|res: Response| res)
}

async fn healthz() -> Response {
    json_no_store(json!({ "ok": true, "service": "poz2-web" }))
}

fn internal(e: impl std::fmt::Display) -> Response {
    eprintln!("poz2-web: internal error: {e}");
    error(StatusCode::INTERNAL_SERVER_ERROR, "internal error")
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> Result<T, Response> {
    match tokio::task::spawn_blocking(f).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(internal(e)),
        Err(e) => Err(internal(e)),
    }
}

#[derive(Deserialize)]
struct ListQuery {
    status: Option<String>,
}

async fn list_reports(State(st): State<Shared>, Query(q): Query<ListQuery>) -> Response {
    let status = match q.status.as_deref() {
        None | Some("") | Some("all") => None,
        Some(s) => match s.parse::<Status>() {
            Ok(s) => Some(s),
            Err(e) => return error(StatusCode::BAD_REQUEST, e),
        },
    };
    let store = st.store.clone();
    match blocking(move || store.list(status)).await {
        Ok(list) => json_no_store(serde_json::to_value(list).unwrap_or_default()),
        Err(res) => res,
    }
}

async fn get_report(State(st): State<Shared>, Path(id): Path<String>) -> Response {
    let store = st.store.clone();
    match blocking(move || store.get(&id)).await {
        Ok(Some(r)) => json_no_store(serde_json::to_value(r).unwrap_or_default()),
        Ok(None) => error(StatusCode::NOT_FOUND, "no such report"),
        Err(res) => res,
    }
}

async fn attachment(
    State(st): State<Shared>,
    Path((id, filename)): Path<(String, String)>,
) -> Response {
    let store = st.store.clone();
    let found = blocking(move || {
        let Some((path, att)) = store.attachment(&id, &filename)? else {
            return Ok(None);
        };
        // The record can outlive its file: that is a 404, not a server fault.
        let Some(mut file) = update::open_regular(&path)? else {
            return Ok(None);
        };
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(Some((att, bytes)))
    })
    .await;
    let (att, bytes) = match found {
        Ok(Some(v)) => v,
        Ok(None) => return error(StatusCode::NOT_FOUND, "no such attachment"),
        Err(res) => return res,
    };
    let Some(kind) = FileKind::from_stored_name(&att.filename) else {
        return error(StatusCode::NOT_FOUND, "no such attachment");
    };
    // Images display inline only if they still sniff as the image they were stored as.
    let inline = kind.is_image() && validate::sniff_image(&bytes) == Some(kind);
    let content_type = if kind.is_image() && !inline {
        "application/octet-stream"
    } else {
        kind.content_type()
    };
    let disposition = format!(
        "{}; filename=\"{}\"",
        if inline { "inline" } else { "attachment" },
        att.filename
    );
    let mut res = bytes.into_response();
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=300"),
    );
    if let Ok(v) = HeaderValue::from_str(&disposition) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    res
}

fn is_internal(ip: IpAddr) -> bool {
    // A listener on `[::]` sees an IPv4 proxy as `::ffff:10.0.0.5`.
    match ip.to_canonical() {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_private() || v4.is_loopback() || (o[0] == 100 && (o[1] & 0xC0) == 64)
        }
        IpAddr::V6(v6) => v6.is_loopback() || (v6.segments()[0] & 0xFE00) == 0xFC00,
    }
}

/// The visitor's address: `X-Real-IP`, else the leftmost `X-Forwarded-For`, else the
/// socket peer. The headers are trusted only from an internal peer (the reverse proxy);
/// the service's firewall admits nothing else.
pub fn client_ip(headers: &HeaderMap, peer: Option<SocketAddr>) -> IpAddr {
    let trust = peer.is_none_or(|p| is_internal(p.ip()));
    if trust {
        let parse = |name: &str| -> Option<IpAddr> {
            let v = headers.get(name)?.to_str().ok()?;
            v.split(',').next()?.trim().parse().ok()
        };
        if let Some(ip) = parse("x-real-ip").or_else(|| parse("x-forwarded-for")) {
            return ip;
        }
    }
    peer.map(|p| p.ip())
        .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
}

fn too_large() -> Response {
    error(
        StatusCode::PAYLOAD_TOO_LARGE,
        "upload too large (20 MB total max)",
    )
}

fn multipart_error(e: axum::extract::multipart::MultipartError) -> Response {
    let status = e.status();
    if status == StatusCode::PAYLOAD_TOO_LARGE {
        too_large()
    } else {
        error(
            StatusCode::BAD_REQUEST,
            format!("bad form data: {}", e.body_text()),
        )
    }
}

/// Read one multipart field, refusing more than `cap` bytes.
async fn read_capped(
    field: &mut axum::extract::multipart::Field<'_>,
    cap: usize,
) -> Result<Option<Vec<u8>>, Response> {
    let mut buf = Vec::new();
    while let Some(chunk) = field.chunk().await.map_err(multipart_error)? {
        if buf.len() + chunk.len() > cap {
            return Ok(None);
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(Some(buf))
}

fn rate_limited(r: Refusal) -> Response {
    let msg = match r {
        Refusal::PerIp { .. } => "too many reports from your address; try again later",
        Refusal::Global { .. } => "the site is taking too many reports right now; try again later",
    };
    refused(&r, msg)
}

fn refused(r: &Refusal, msg: &str) -> Response {
    let mut res = error(StatusCode::TOO_MANY_REQUESTS, msg);
    if let Ok(v) = HeaderValue::from_str(&r.retry_after_secs().to_string()) {
        res.headers_mut().insert(header::RETRY_AFTER, v);
    }
    res
}

/// The text fields by name, and the uploads as `(file name, bytes)`.
type Form = (HashMap<String, String>, Vec<(String, Vec<u8>)>);

/// Read a report's form within its size and count limits.
async fn read_form(request: Request) -> Result<Form, Response> {
    let mut mp = Multipart::from_request(request, &())
        .await
        .map_err(|_| error(StatusCode::BAD_REQUEST, "expected multipart/form-data"))?;

    let mut text: HashMap<String, String> = HashMap::new();
    let mut uploads: Vec<(String, Vec<u8>)> = Vec::new();
    loop {
        let mut field = match mp.next_field().await {
            Ok(Some(f)) => f,
            Ok(None) => break,
            Err(e) => return Err(multipart_error(e)),
        };
        let name = field.name().unwrap_or("").to_string();
        if name.len() > MAX_FIELD_NAME {
            return Err(error(StatusCode::BAD_REQUEST, "a form field name is too long"));
        }
        if let Some(file_name) = field.file_name().map(str::to_string) {
            let Some(bytes) = (match read_capped(&mut field, MAX_IMAGE_BYTES).await {
                Ok(b) => b,
                Err(res) => return Err(res),
            }) else {
                return Err(error(
                    StatusCode::BAD_REQUEST,
                    format!(
                        "{}: too large (8 MB max)",
                        validate::sanitize_filename(&file_name)
                    ),
                ));
            };
            if file_name.is_empty() && bytes.is_empty() {
                continue; // an empty file input
            }
            if uploads.len() >= MAX_FILES {
                return Err(error(
                    StatusCode::BAD_REQUEST,
                    format!("at most {MAX_FILES} files per report"),
                ));
            }
            uploads.push((file_name, bytes));
        } else {
            if text.len() >= 32 {
                return Err(error(StatusCode::BAD_REQUEST, "too many form fields"));
            }
            let Some(bytes) = (match read_capped(&mut field, MAX_TEXT_FIELD).await {
                Ok(b) => b,
                Err(res) => return Err(res),
            }) else {
                return Err(error(StatusCode::BAD_REQUEST, format!("field {name} is too long")));
            };
            let Ok(value) = String::from_utf8(bytes) else {
                return Err(error(
                    StatusCode::BAD_REQUEST,
                    format!("field {name} is not UTF-8 text"),
                ));
            };
            text.insert(name, value);
        }
    }
    Ok((text, uploads))
}

async fn submit(State(st): State<Shared>, request: Request) -> Response {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0);
    let ip = client_ip(request.headers(), peer);

    let declared_len = request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    if declared_len.is_some_and(|n| n > st.cfg.max_body_bytes as u64) {
        return too_large();
    }

    if let Err(r) = st
        .limiter
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .attempt(ip, Instant::now())
    {
        return rate_limited(r);
    }

    let form = match tokio::time::timeout(st.cfg.body_timeout, read_form(request)).await {
        Ok(form) => form,
        Err(_) => return error(StatusCode::REQUEST_TIMEOUT, "the upload took too long"),
    };
    let (text, uploads) = match form {
        Ok(form) => form,
        Err(res) => return res,
    };

    // Honeypot: a hidden field people never fill. Pretend success, store nothing.
    if text.get("website").is_some_and(|v| !v.trim().is_empty()) {
        return json_no_store(json!({ "ok": true, "id": "RPT-0000" }));
    }

    let draft = match build_report(&text) {
        Ok(d) => d,
        Err(msg) => return error(StatusCode::BAD_REQUEST, msg),
    };
    let mut files = Vec::with_capacity(uploads.len());
    for (idx, (name, bytes)) in uploads.into_iter().enumerate() {
        let kind = match validate::classify(&name, &bytes) {
            Ok(k) => k,
            Err(msg) => return error(StatusCode::BAD_REQUEST, msg),
        };
        files.push(NewFile {
            stored_name: validate::stored_name(idx + 1, &name, kind),
            kind,
            bytes,
        });
    }

    let store = st.store.clone();
    let report = match blocking(move || store.create(draft, files)).await {
        Ok(r) => r,
        Err(res) => return res,
    };
    st.limiter
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .saved(Instant::now());
    eprintln!(
        "poz2-web: saved {} ({} attachment(s)): {}",
        report.id,
        report.attachments.len(),
        report.title
    );
    json_no_store(json!({ "ok": true, "id": report.id }))
}

fn one_of(field: &str, value: &str, allowed: &[&str], required: bool) -> Result<String, String> {
    let v = value.trim();
    if v.is_empty() && !required {
        return Ok(String::new());
    }
    allowed
        .iter()
        .find(|a| **a == v)
        .map(|a| a.to_string())
        .ok_or_else(|| format!("pick a {field} from the list"))
}

fn build_report(text: &HashMap<String, String>) -> Result<NewReport, String> {
    let get = |k: &str| text.get(k).map(String::as_str).unwrap_or("");
    let reporter = clean_text("Your name", get("reporter"), 40, false)?;
    let title = clean_text("Title", get("title"), 140, false)?;
    let description = clean_text("What happened", get("description"), 6000, true)?;
    if title.is_empty() {
        return Err("a short title is required".into());
    }
    if description.is_empty() {
        return Err("please describe what happened".into());
    }
    Ok(NewReport {
        reporter: if reporter.is_empty() {
            "Anonymous".into()
        } else {
            reporter
        },
        category: one_of("category", get("category"), CATEGORIES, true)?,
        severity: one_of("severity", get("severity"), SEVERITIES, true)?,
        army: one_of("army", get("army"), ARMIES, false)?,
        map: clean_text("Map", get("map"), 80, false)?,
        build: clean_text("Build", get("build"), 64, false)?,
        title,
        description,
        expected: clean_text("Expected behavior", get("expected"), 2000, true)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Milestone 65: the game's Report Bug button links to `/?build=..&map=..&army=..`;
    /// the page must read all three and the form must have the fields they fill.
    #[test]
    fn m65_report_form_prefills_from_the_game_link() {
        assert!(APP_JS.contains(r#"["build", "map", "army"].forEach"#));
        assert!(APP_JS.contains("new URLSearchParams(location.search)"));
        for alias in ["west_german: \"OKW\"", "aef: \"USF\"", "german: \"Wehrmacht\""] {
            assert!(APP_JS.contains(alias), "{alias}");
        }
        for field in [r#"name="build""#, r#"name="map""#, r#"<select name="army">"#] {
            assert!(INDEX_HTML.contains(field), "{field}");
        }
        // Every army the game sends is a choice the server accepts.
        for army in ["Soviet", "Wehrmacht", "USF", "OKW", "British"] {
            assert!(ARMIES.contains(&army), "{army}");
        }
    }

    #[test]
    fn client_ip_prefers_proxy_headers_from_internal_peers() {
        let mut h = HeaderMap::new();
        h.insert(
            "x-forwarded-for",
            HeaderValue::from_static("198.51.100.7, 10.0.0.1"),
        );
        let proxy: SocketAddr = "10.0.0.5:40000".parse().unwrap();
        assert_eq!(
            client_ip(&h, Some(proxy)),
            "198.51.100.7".parse::<IpAddr>().unwrap()
        );
        h.insert("x-real-ip", HeaderValue::from_static("203.0.113.9"));
        assert_eq!(
            client_ip(&h, Some(proxy)),
            "203.0.113.9".parse::<IpAddr>().unwrap()
        );
        let outsider: SocketAddr = "198.51.100.200:5000".parse().unwrap();
        assert_eq!(
            client_ip(&h, Some(outsider)),
            outsider.ip(),
            "headers from outside are ignored"
        );
        assert_eq!(client_ip(&HeaderMap::new(), Some(proxy)), proxy.ip());

        // Milestone 86: the same peers as a dual-stack listener reports them.
        let mapped: SocketAddr = "[::ffff:10.0.0.5]:40000".parse().unwrap();
        assert_eq!(
            client_ip(&h, Some(mapped)),
            "203.0.113.9".parse::<IpAddr>().unwrap()
        );
        let mapped_outsider: SocketAddr = "[::ffff:198.51.100.200]:5000".parse().unwrap();
        assert_eq!(client_ip(&h, Some(mapped_outsider)), mapped_outsider.ip());
    }
}
