//! HTTP side: the pages, the report form's intake, the project's GitHub issues, the
//! leaderboards, the encyclopedia and the Steam sign-in that links a player key.
//!
//! A report can only be added. There is deliberately no endpoint that shows, changes or deletes
//! one: anybody can write a report, nobody has looked at it yet, and its screenshots and logs
//! may hold private things. Triage happens through the CLI on the host.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path as FsPath, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::rejection::FormRejection;
use axum::extract::{
    ConnectInfo, DefaultBodyLimit, FromRequest, Multipart, Path, Query, Request, State,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{any, get, post};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::Semaphore;

use crate::encyclopedia::{COVERS, Catalog, Codex, Corner, DUEL_RANGE, Duel, Source};
use crate::github::{self, IssueBoard, IssueSource};
use crate::https;
use crate::identity::{self, Identity, LinkRefusal, Linked, RemoveRefusal, SignIn, clean_name};
use crate::ladder::{self, Ask, Ladder, Mode};
use crate::metrics::{self, ReleaseSource, WebMetrics};
use crate::ratelimit::{Limits, RateLimiter, Refusal};
use crate::stats::Report;
use crate::steam::{self, Coh2Match, DevicePasses, Pairs, Pending, PendingSignIns, RelicClient, STATE_TTL, SteamVerifier};
use crate::store::{NewFile, NewReport, Store};
use crate::time::rfc3339;
use crate::update::{self, Platform, UpdateConfig};
use crate::validate::{
    self, ARMIES, CATEGORIES, MAX_FILES, MAX_IMAGE_BYTES, SEVERITIES, clean_text,
};

const HOME_HTML: &str = include_str!("assets/home.html");
// The form keeps the name it had as the front page: a `poz2-render` test reads the file.
const BUGS_HTML: &str = include_str!("assets/index.html");
const APP_CSS: &str = include_str!("assets/app.css");
const APP_JS: &str = include_str!("assets/app.js");
const LADDER_HTML: &str = include_str!("assets/ladder.html");
const LADDER_JS: &str = include_str!("assets/ladder.js");
const ENCYCLOPEDIA_HTML: &str = include_str!("assets/encyclopedia.html");
const ENCYCLOPEDIA_JS: &str = include_str!("assets/encyclopedia.js");
const LINK_HTML: &str = include_str!("assets/link.html");
const ADMIN_HTML: &str = include_str!("assets/admin.html");
const LINK_ABOUT: &str = include_str!("assets/link_about.html");

/// The site's typefaces (SIL Open Font License, which goes with them), served from here so no
/// visitor's browser asks a font service. Browsers keep them for a year without asking again:
/// a changed file needs a new name.
const FONTS: [(&str, &str, &[u8]); 5] = [
    ("BarlowCondensed-Bold.woff2", "font/woff2", include_bytes!("assets/fonts/BarlowCondensed-Bold.woff2")),
    ("BarlowCondensed-SemiBold.woff2", "font/woff2", include_bytes!("assets/fonts/BarlowCondensed-SemiBold.woff2")),
    ("Barlow-Medium.woff2", "font/woff2", include_bytes!("assets/fonts/Barlow-Medium.woff2")),
    ("Barlow-Regular.woff2", "font/woff2", include_bytes!("assets/fonts/Barlow-Regular.woff2")),
    ("OFL-Barlow.txt", "text/plain; charset=utf-8", include_bytes!("assets/fonts/OFL-Barlow.txt")),
];

/// The gallery picture behind the homepage's headline, when the media folder has it.
const HERO_IMAGE: &str = "main-menu.jpg";

/// The navigation bar's links: path, text.
const NAV: [(&str, &str); 6] = [
    ("/", "Home"),
    ("/ladder", "Ladder"),
    ("/encyclopedia", "Encyclopedia"),
    ("/link", "Link Steam"),
    ("/bugs", "Report a Bug"),
    ("https://github.com/platoon-of-zeroes/poz2", "GitHub"),
];

const FOOTER: &str = r#"<footer class="foot">
  <p>Platoon of Zeroes 2 is free, open-source software under the GPL-3.0-or-later license.</p>
  <p>Platoon of Zeroes 2 is an independent community project and is not affiliated with or endorsed by Relic Entertainment or SEGA.</p>
</footer>"#;

/// Query keys of the game's Report Bug link, which opens `/` with them.
const REPORT_KEYS: [&str; 4] = ["build", "map", "army", "report"];

/// Content-Security-Policy of the pages: everything from this origin, nothing inline.
const PAGE_CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
img-src 'self' blob: data:; font-src 'self'; connect-src 'self'; form-action 'self'; base-uri 'none'; \
frame-ancestors 'none'";

/// The site's address when neither `--public-url` nor the request names one.
pub const DEFAULT_PUBLIC_URL: &str = "https://poz2.org";
/// Holds the state token of the sign-in this browser started, so nobody can finish a sign-in
/// that somebody else began.
const LINK_COOKIE: &str = "poz2_link";

/// Longest form field name, in bytes. Names come back in error messages.
const MAX_FIELD_NAME: usize = 64;
/// Largest text field, in bytes.
const MAX_TEXT_FIELD: usize = 64 * 1024;

/// Duels fought at the same time, each on a thread or more of its own.
const DUELS_AT_ONCE: usize = 2;
/// How long a duel waits for its turn.
const DUEL_QUEUE: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, Debug)]
pub struct AppConfig {
    pub limits: Limits,
    /// How often one address may ask for leaderboards and matches.
    pub reading: Limits,
    /// How often one address may start a Steam sign-in.
    pub linking: Limits,
    /// How often one address may let two units fight in the encyclopedia.
    pub dueling: Limits,
    /// What the encyclopedia shows.
    pub codex: Codex,
    /// How long those fights may take (longer answers 503).
    pub duel_timeout: Duration,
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
            linking: Limits::linking(),
            dueling: Limits::dueling(),
            codex: Codex::default(),
            duel_timeout: Duration::from_secs(8),
            max_body_bytes: 20 * 1024 * 1024,
            body_timeout: Duration::from_secs(120),
        }
    }
}

/// How `/link` reaches the outside world.
#[derive(Clone)]
pub struct LinkConfig {
    /// The site's address (see [`parse_public_url`]). Without one, the request's `Host` counts.
    pub public_url: Option<String>,
    pub steam: Arc<dyn SteamVerifier>,
    pub relic: Arc<dyn RelicClient>,
}

impl Default for LinkConfig {
    /// The real Steam and Relic services.
    fn default() -> Self {
        LinkConfig { public_url: None, steam: Arc::new(steam::Online), relic: Arc::new(steam::Online) }
    }
}

struct AppState {
    store: Arc<Store>,
    issues: Arc<IssueBoard>,
    metrics: Arc<WebMetrics>,
    limiter: Mutex<RateLimiter>,
    cfg: AppConfig,
    /// Client releases (Milestone 67), token-gated and public; `None` answers 404 everywhere.
    updates: Option<UpdateConfig>,
    /// The leaderboards; `None` answers 404.
    ladder: Option<Arc<Ladder>>,
    /// Optional folder holding `gallery.json` and public gameplay screenshots served at `/media/*`.
    media_dir: Option<PathBuf>,
    readers: Mutex<RateLimiter>,
    links: LinkConfig,
    linkers: Mutex<RateLimiter>,
    sign_ins: PendingSignIns,
    passes: DevicePasses,
    duellists: Mutex<RateLimiter>,
    arena: Arc<Semaphore>,
}

#[derive(Deserialize)]
struct GalleryItem {
    file: String,
    title: String,
    #[serde(default)]
    caption: String,
}

type Shared = Arc<AppState>;

/// The site's routes, with client release distribution off.
pub fn router(store: Store, cfg: AppConfig) -> Router {
    router_with_updates(store, cfg, None)
}

/// The site's routes; `updates` turns on the public `/download/*` and the token-gated
/// `/api/update/*` endpoints.
pub fn router_with_updates(store: Store, cfg: AppConfig, updates: Option<UpdateConfig>) -> Router {
    site(store, cfg, updates, None)
}

/// The whole site; `ladder` turns on the leaderboards.
pub fn site(store: Store, cfg: AppConfig, updates: Option<UpdateConfig>, ladder: Option<Ladder>) -> Router {
    site_with_media(store, cfg, updates, ladder, None)
}

/// The whole site, plus an optional public screenshot gallery folder served at `/media/*`.
pub fn site_with_media(
    store: Store,
    cfg: AppConfig,
    updates: Option<UpdateConfig>,
    ladder: Option<Ladder>,
    media_dir: Option<PathBuf>,
) -> Router {
    site_with_links(store, cfg, updates, ladder, media_dir, LinkConfig::default())
}

/// The whole site, with a say in how Steam sign-ins are checked. Linking needs the ladder's
/// folder, so without a ladder its routes answer 404.
pub fn site_with_links(
    store: Store,
    cfg: AppConfig,
    updates: Option<UpdateConfig>,
    ladder: Option<Ladder>,
    media_dir: Option<PathBuf>,
    links: LinkConfig,
) -> Router {
    let issues = Arc::new(IssueBoard::open(store.root()));
    site_with_issues(store, cfg, updates, ladder, media_dir, links, issues)
}

/// The whole site, showing the GitHub issues of `issues`. No router asks GitHub: only
/// [`serve`] starts what keeps them up to date.
pub fn site_with_issues(
    store: Store,
    cfg: AppConfig,
    updates: Option<UpdateConfig>,
    ladder: Option<Ladder>,
    media_dir: Option<PathBuf>,
    links: LinkConfig,
    issues: Arc<IssueBoard>,
) -> Router {
    let metrics = Arc::new(WebMetrics::open(store.root()));
    site_with_metrics(store, cfg, updates, ladder, media_dir, links, issues, metrics)
}

/// The whole site, counting in `metrics`. No router writes them to disk or asks GitHub for its
/// downloads: only [`serve`] starts what does.
#[expect(clippy::too_many_arguments, reason = "one per part of the site")]
pub fn site_with_metrics(
    store: Store,
    cfg: AppConfig,
    updates: Option<UpdateConfig>,
    ladder: Option<Ladder>,
    media_dir: Option<PathBuf>,
    links: LinkConfig,
    issues: Arc<IssueBoard>,
    metrics: Arc<WebMetrics>,
) -> Router {
    let state = Arc::new(AppState {
        store: Arc::new(store),
        issues,
        metrics,
        limiter: Mutex::new(RateLimiter::new(cfg.limits)),
        cfg,
        updates,
        ladder: ladder.map(Arc::new),
        media_dir,
        readers: Mutex::new(RateLimiter::new(cfg.reading)),
        links,
        linkers: Mutex::new(RateLimiter::new(cfg.linking)),
        sign_ins: PendingSignIns::default(),
        passes: DevicePasses::default(),
        duellists: Mutex::new(RateLimiter::new(cfg.dueling)),
        arena: Arc::new(Semaphore::new(DUELS_AT_ONCE)),
    });
    Router::new()
        .route("/", get(home))
        .route("/bugs", get(bugs_page))
        .route("/media/{filename}", get(media_file))
        .route(
            "/app.css",
            get(|| async { asset(APP_CSS, "text/css; charset=utf-8") }),
        )
        .route(
            "/app.js",
            get(|| async { asset(APP_JS, "text/javascript; charset=utf-8") }),
        )
        .route("/fonts/{name}", get(font))
        .route("/healthz", get(healthz))
        // Reading answers the 404 of an unknown path, not 405: there is nothing to see here.
        .route("/api/reports", post(submit).fallback(|| async { not_found() }))
        .route("/api/issues", get(github_issues))
        .route("/ladder", get(ladder_page))
        .route(
            "/ladder.js",
            get(|| async { asset(LADDER_JS, "text/javascript; charset=utf-8") }),
        )
        .route("/api/ladder", get(ladder_board))
        .route("/api/ladder/player", get(ladder_player))
        .route("/api/matches", get(ladder_matches))
        .route("/encyclopedia", get(encyclopedia_page))
        .route(
            "/encyclopedia.js",
            get(|| async { asset(ENCYCLOPEDIA_JS, "text/javascript; charset=utf-8") }),
        )
        .route("/api/encyclopedia/units", get(encyclopedia_units))
        .route("/api/encyclopedia/units/{id}", get(encyclopedia_unit))
        .route("/api/encyclopedia/duel", get(encyclopedia_duel))
        .route("/link", get(link_page))
        .route("/link/start", get(steam_start))
        .route("/link/devices/remove", post(remove_device).fallback(|| async { Redirect::to("/link") }))
        .route("/auth/steam", get(steam_start))
        .route("/auth/steam/callback", get(steam_callback))
        .route("/api/identity/status", get(identity_status))
        .route("/download/manifest.json", get(public_manifest))
        .route("/download/manifest.json.sig", get(public_signature))
        .route("/download/{platform}", get(public_download))
        // `any`, not `get`: a POST must answer the same 404 as an unknown path, not 405.
        .route("/api/update/manifest", any(update_manifest))
        .route("/api/update/signature", any(update_signature))
        .route("/api/update/download/{platform}", any(update_download))
        .route("/admin/stats", any(stats_page))
        .route("/api/admin/stats", any(stats_json))
        .fallback(|| async { not_found() })
        .layer(DefaultBodyLimit::max(cfg.max_body_bytes))
        .layer(axum::middleware::map_response(security_headers))
        .with_state(state)
}

/// Serve until SIGINT or SIGTERM, with the issues and the download counts `github` has.
#[expect(clippy::too_many_arguments, reason = "one per part of the site, from one caller")]
pub async fn serve(
    bind: SocketAddr,
    store: Store,
    cfg: AppConfig,
    updates: Option<UpdateConfig>,
    ladder: Option<Ladder>,
    media_dir: Option<PathBuf>,
    links: LinkConfig,
    github: Arc<impl IssueSource + ReleaseSource + 'static>,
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
    if let Some(m) = &media_dir {
        eprintln!("poz2-web: gallery media enabled from {}", m.display());
    }
    if !https::tls_cpu_supported() {
        eprintln!("poz2-web: warning: this CPU lacks the AES/AVX2 features HTTPS needs; Steam sign-ins and the GitHub issues will fail");
    }
    // The encyclopedia is worked out before anybody asks for it.
    std::thread::Builder::new().name("encyclopedia".into()).spawn(move || drop(cfg.codex.catalog().index()))?;
    let issues = Arc::new(IssueBoard::open(store.root()));
    github::watch(issues.clone(), github.clone())?;
    let metrics = Arc::new(WebMetrics::open(store.root()));
    metrics::watch(metrics.clone(), github)?;
    metrics::keep_saved(metrics.clone())?;
    axum::serve(
        listener,
        site_with_metrics(store, cfg, updates, ladder, media_dir, links, issues, metrics.clone())
            .into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;
    if let Err(e) = metrics.save() {
        eprintln!("poz2-web: metrics not saved: {e}");
    }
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

/// The maintainers' statistics, behind the same token and the same 404 as the releases.
async fn stats_report(st: Shared, method: &Method, headers: &HeaderMap) -> Result<Report, Response> {
    let allowed = |cfg: &UpdateConfig| update::readable_method(method) && cfg.authorized_or_bearer(headers);
    if !st.updates.as_ref().is_some_and(allowed) {
        return Err(not_found());
    }
    blocking(move || {
        let server = st.ladder.as_ref().map(|ladder| ladder.dir());
        Ok(Report::new(&st.metrics.numbers(), server, metrics::unix_now()))
    })
    .await
}

async fn stats_json(State(st): State<Shared>, method: Method, headers: HeaderMap) -> Response {
    match stats_report(st, &method, &headers).await {
        Ok(report) => {
            let mut res = axum::Json(report).into_response();
            update::no_store(&mut res);
            res
        }
        Err(res) => res,
    }
}

async fn stats_page(State(st): State<Shared>, method: Method, headers: HeaderMap) -> Response {
    match stats_report(st, &method, &headers).await {
        Ok(report) => {
            let mut res = page(with_frame(ADMIN_HTML, "").replace("<!--stats-->", &report.html()));
            update::no_store(&mut res);
            res
        }
        Err(res) => res,
    }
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

/// Public direct binary download (`/download/windows` or `/download/linux`) so players can
/// grab the latest signed client straight from the homepage without navigating GitHub.
async fn public_download(State(st): State<Shared>, uri: Uri) -> Response {
    let Some(cfg) = st.updates.clone() else {
        return not_found();
    };
    let Some(platform) = uri
        .path()
        .strip_prefix("/download/")
        .and_then(Platform::parse)
    else {
        return not_found();
    };
    let release = match blocking(move || update::open_public_release(&cfg, platform)).await {
        Ok(Some(v)) => v,
        Ok(None) => return not_found(),
        Err(res) => return res,
    };
    let update::PublicRelease { file, len, filename, version } = release;
    let count = move || st.metrics.downloaded(version.as_deref(), platform);
    let mut res = Response::new(update::stream_file_then(file, len, count));
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    if let Ok(disp) = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\"")) {
        h.insert(header::CONTENT_DISPOSITION, disp);
    }
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    res
}

/// PT-10: the live release's `manifest.json`, for the updater of a client that came from
/// `/download/*` and so has no token. The bytes are the file's own: the signature covers them.
async fn public_manifest(State(st): State<Shared>, method: Method, headers: HeaderMap) -> Response {
    let res = public_release_file(&st, "application/json", update::read_manifest).await;
    if method == Method::GET && res.status() == StatusCode::OK {
        st.metrics.checked_for_update(headers.get(header::USER_AGENT).and_then(|agent| agent.to_str().ok()));
    }
    res
}

/// PT-10: `manifest.json.sig`, the Ed25519 signature of [`public_manifest`]'s bytes.
async fn public_signature(State(st): State<Shared>) -> Response {
    public_release_file(&st, "text/plain; charset=utf-8", |cfg| {
        update::read_signature(cfg).map(|sig| sig.map(String::into_bytes))
    })
    .await
}

/// What `read` finds in the release folder, cacheable for a minute; the plain 404 when
/// releases are off or there is no usable file.
async fn public_release_file(
    st: &AppState,
    content_type: &'static str,
    read: fn(&UpdateConfig) -> std::io::Result<Option<Vec<u8>>>,
) -> Response {
    let Some(cfg) = st.updates.clone() else {
        return not_found();
    };
    match blocking(move || read(&cfg)).await {
        Ok(Some(bytes)) => (
            [(header::CONTENT_TYPE, content_type), (header::CACHE_CONTROL, "public, max-age=60")],
            bytes,
        )
            .into_response(),
        Ok(None) => not_found(),
        Err(res) => res,
    }
}

fn json_no_store(value: serde_json::Value) -> Response {
    let mut res = axum::Json(value).into_response();
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

fn asset(body: impl Into<Body>, content_type: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body.into(),
    )
        .into_response()
}

async fn font(Path(name): Path<String>) -> Response {
    let Some((_, content_type, bytes)) = FONTS.iter().find(|(n, ..)| *n == name) else {
        return not_found();
    };
    (
        [
            (header::CONTENT_TYPE, *content_type),
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
        ],
        *bytes,
    )
        .into_response()
}

/// `html` with the navigation bar (the page at `current` marked) and the footer in place.
fn with_frame(html: &str, current: &str) -> String {
    let mut nav = String::from(
        r#"<header class="site">
  <div class="site-inner">
    <a class="brand" href="/">
      <svg class="brand-star" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M12 1l2.6 8.2h8.6l-7 5 2.7 8.3-6.9-5.1-6.9 5.1 2.7-8.3-7-5h8.6z"/></svg>
      <span><span class="brand-name">Platoon of Zeroes 2</span> <span class="brand-sub">POZ2</span></span>
    </a>
    <nav class="site-nav" aria-label="Site">
"#,
    );
    for (href, text) in NAV {
        let extra = if href == current {
            r#" aria-current="page""#
        } else if href.starts_with("https://") {
            r#" rel="noopener noreferrer""#
        } else {
            ""
        };
        nav.push_str(&format!("      <a href=\"{href}\"{extra}>{text}</a>\n"));
    }
    nav.push_str("    </nav>\n  </div>\n</header>");
    html.replace("<!--nav-->", &nav).replace("<!--footer-->", FOOTER)
}

pub(crate) fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// The form's address for a link that means the form: the game opens
/// `/?build=...&map=...&army=...`, from when the form was the front page.
fn report_link(query: Option<&str>) -> Option<String> {
    let query = query?;
    let is_report = |pair: &str| REPORT_KEYS.contains(&pair.split('=').next().unwrap_or(pair));
    query.split('&').any(is_report).then(|| format!("/bugs?{query}"))
}

fn media_content_type(name: &str) -> Option<&'static str> {
    if name.is_empty()
        || name.len() > 64
        || name.contains("..")
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return None;
    }
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        Some("image/jpeg")
    } else if lower.ends_with(".png") {
        Some("image/png")
    } else if lower.ends_with(".webp") {
        Some("image/webp")
    } else {
        None
    }
}

/// The picture behind the headline; without one the hero keeps its plain background.
fn render_hero(dir: &FsPath) -> String {
    if !dir.join(HERO_IMAGE).is_file() {
        return String::new();
    }
    format!("<img class=\"hero-image\" src=\"/media/{HERO_IMAGE}\" alt=\"\" fetchpriority=\"high\">")
}

fn render_gallery(dir: &FsPath) -> String {
    let Ok(raw) = std::fs::read_to_string(dir.join("gallery.json")) else {
        return String::new();
    };
    let Ok(items) = serde_json::from_str::<Vec<GalleryItem>>(&raw) else {
        return String::new();
    };
    let mut cards = String::new();
    for item in items.into_iter().take(12) {
        if media_content_type(&item.file).is_none() || !dir.join(&item.file).is_file() {
            continue;
        }
        let file = escape_html(&item.file);
        let title = escape_html(item.title.trim());
        let caption = escape_html(item.caption.trim());
        cards.push_str(&format!(
            "      <figure class=\"shot\"><a href=\"/media/{file}\" target=\"_blank\" rel=\"noopener\"><img src=\"/media/{file}\" alt=\"{title}\" loading=\"lazy\"></a><figcaption><strong>{title}</strong>"
        ));
        if !caption.is_empty() {
            cards.push_str(&format!("<span>{caption}</span>"));
        }
        cards.push_str("</figcaption></figure>\n");
    }
    if cards.is_empty() {
        return String::new();
    }
    format!(
        "  <section class=\"plate\" aria-labelledby=\"gallery-title\">\n    <h2 class=\"plate-title\" id=\"gallery-title\"><span>Screenshots</span></h2>\n    <div class=\"gallery\">\n{cards}    </div>\n    <p class=\"gallery-note\">Captured in POZ2 using a local Steam copy of Company of Heroes 2. Click any image for full size.</p>\n  </section>"
    )
}

async fn media_file(State(st): State<Shared>, Path(filename): Path<String>) -> Response {
    let Some(dir) = st.media_dir.clone() else {
        return not_found();
    };
    let Some(ctype) = media_content_type(&filename) else {
        return not_found();
    };
    let path = dir.join(&filename);
    match blocking(move || std::fs::read(path)).await {
        Ok(bytes) => (
            [
                (header::CONTENT_TYPE, ctype),
                (header::CACHE_CONTROL, "public, max-age=86400"),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => not_found(),
    }
}

fn format_mb(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1.0 {
        format!("{mb:.1} MB")
    } else {
        format!("{} KB", (bytes / 1024).max(1))
    }
}

fn render_downloads(release: Option<&update::LiveRelease>) -> String {
    let mut out = String::new();
    let has_direct = release.is_some_and(|r| r.windows.is_some() || r.linux.is_some());
    if let Some(rel) = release.filter(|_| has_direct) {
        if let Some(win) = &rel.windows {
            out.push_str(&format!(
                "      <a class=\"btn btn-brass\" href=\"/download/windows\">Download for Windows <span class=\"btn-meta\">.exe &middot; {}</span></a>\n",
                format_mb(win.size)
            ));
        }
        if let Some(lin) = &rel.linux {
            out.push_str(&format!(
                "      <a class=\"btn btn-steel\" href=\"/download/linux\">Download for Linux <span class=\"btn-meta\">{}</span></a>\n",
                format_mb(lin.size)
            ));
        }
    } else {
        out.push_str(
            "      <a class=\"btn btn-brass\" href=\"https://github.com/platoon-of-zeroes/poz2/releases/latest\" rel=\"noopener noreferrer\">Download Latest Release</a>\n",
        );
    }
    out.push_str("      <a class=\"btn btn-text\" href=\"/ladder\">Live Ladder</a>\n");
    out.push_str("      <a class=\"btn btn-text\" href=\"https://github.com/platoon-of-zeroes/poz2\" rel=\"noopener noreferrer\">View Source on GitHub</a>");
    out
}

fn render_checksums(release: Option<&update::LiveRelease>) -> String {
    let Some(rel) = release else {
        return String::new();
    };
    let mut rows = String::new();
    if let Some(sha) = rel.windows.as_ref().and_then(|w| w.sha256.as_deref()) {
        rows.push_str(&format!(
            "      <li><strong>Windows (.exe):</strong> <code>{}</code></li>\n",
            escape_html(sha)
        ));
    }
    if let Some(sha) = rel.linux.as_ref().and_then(|l| l.sha256.as_deref()) {
        rows.push_str(&format!(
            "      <li><strong>Linux:</strong> <code>{}</code></li>\n",
            escape_html(sha)
        ));
    }
    if rows.is_empty() {
        return String::new();
    }
    format!(
        "    <details class=\"checksums\">\n      <summary>Verify download SHA-256 checksums (v{})</summary>\n      <ul>\n{rows}      </ul>\n    </details>",
        escape_html(&rel.version)
    )
}

/// The homepage, with the version of the client release this server hands out, if any.
async fn home(State(st): State<Shared>, uri: Uri) -> Response {
    static HOME: LazyLock<String> = LazyLock::new(|| with_frame(HOME_HTML, "/"));
    if let Some(form) = report_link(uri.query()) {
        return Redirect::to(&form).into_response();
    }
    let release = match st.updates.clone() {
        Some(cfg) => tokio::task::spawn_blocking(move || update::live_release(&cfg)).await.ok().flatten(),
        None => None,
    };
    let (hero, gallery) = match st.media_dir.clone() {
        Some(dir) => tokio::task::spawn_blocking(move || (render_hero(&dir), render_gallery(&dir)))
            .await
            .unwrap_or_default(),
        None => Default::default(),
    };
    let badge = release
        .as_ref()
        .map(|r| format!(r#"<span class="version">Latest: v{}</span>"#, escape_html(&r.version)))
        .unwrap_or_default();
    let downloads = render_downloads(release.as_ref());
    let checksums = render_checksums(release.as_ref());
    page(
        HOME.replace("<!--hero-image-->", &hero)
            .replace("<!--version-->", &badge)
            .replace("<!--downloads-->", &downloads)
            .replace("<!--checksums-->", &checksums)
            .replace("<!--gallery-->", &gallery),
    )
}

async fn bugs_page() -> Response {
    static BUGS: LazyLock<String> = LazyLock::new(|| with_frame(BUGS_HTML, "/bugs"));
    page(BUGS.as_str())
}

fn page(html: impl Into<Body>) -> Response {
    let mut res = asset(html, "text/html; charset=utf-8");
    res.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(PAGE_CSP),
    );
    res
}

async fn ladder_page(State(st): State<Shared>) -> Response {
    static LADDER: LazyLock<String> = LazyLock::new(|| with_frame(LADDER_HTML, "/ladder"));
    if st.ladder.is_some() { page(LADDER.as_str()) } else { not_found() }
}

#[derive(Deserialize)]
struct LadderQuery {
    mode: Option<String>,
    faction: Option<String>,
    search: Option<String>,
    name: Option<String>,
    pubkey: Option<String>,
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
        let search: String = q.search.unwrap_or_default().trim().chars().take(ladder::MAX_QUESTION).collect();
        let limit = q.limit.unwrap_or(ladder::MAX_ROWS);
        let found = blocking(move || Ok((ladder.board(mode, faction, &search, limit)?, ladder.newcomers(&search, limit)?)));
        let (rows, newcomers) = found.await?;
        Ok(json_no_store(json!({ "mode": mode, "faction": faction, "rows": rows, "newcomers": newcomers })))
    };
    answer.await.unwrap_or_else(|res: Response| res)
}

async fn ladder_player(State(st): State<Shared>, headers: HeaderMap, peer: Peer, Query(q): Query<LadderQuery>) -> Response {
    let answer = async {
        let ladder = reading(&st, &headers, peer.map(|p| p.0.0))?;
        let name: String = q.name.unwrap_or_default().trim().chars().take(ladder::MAX_QUESTION).collect();
        let pubkey = q.pubkey.unwrap_or_default();
        if !pubkey.is_empty() && !identity::valid_pubkey(&pubkey) {
            return Err(error(StatusCode::BAD_REQUEST, "pubkey is 64 lower-case hex characters"));
        }
        if name.is_empty() && pubkey.is_empty() {
            return Err(error(StatusCode::BAD_REQUEST, "name or pubkey is missing"));
        }
        let limit = q.limit.unwrap_or(20);
        // A key counts for more than a name: the player may have another name in the game now.
        let found = blocking(move || {
            ladder.profile(if pubkey.is_empty() { Ask::Name(&name) } else { Ask::Key(&pubkey) }, limit)
        });
        Ok(json_no_store(json!(found.await?)))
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

/// Under the encyclopedia's headline: whose numbers these are.
fn codex_note(source: Source) -> &'static str {
    match source {
        Source::Estimates => {
            "<strong>These are estimates, not the retail game&rsquo;s values.</strong> This site has no game files, so \
             POZ2&rsquo;s combat rules run here on its built-in stand-in tables. The Encyclopedia inside POZ2 reads the \
             real values from your own copy of Company of Heroes 2."
        }
        Source::Retail => {
            "<strong>Real Company of Heroes 2 combat stats</strong>, powered by POZ2&rsquo;s deterministic simulation. \
             Asset-free."
        }
    }
}

/// The encyclopedia's page. A link to a unit or to a comparison carries its name into the title
/// and the preview that chats make of it: the catalog's name, never the words of the address.
async fn encyclopedia_page(State(st): State<Shared>, uri: Uri) -> Response {
    static PAGE: LazyLock<String> = LazyLock::new(|| with_frame(ENCYCLOPEDIA_HTML, "/encyclopedia"));
    let query = query_pairs(&uri);
    let codex = st.cfg.codex;
    let found = blocking(move || {
        let catalog = codex.catalog();
        let unit = |key: &str| {
            let (_, id) = query.iter().find(|(k, _)| k == key)?;
            catalog.find(id).map(|at| &catalog.units()[at])
        };
        Ok((codex_note(catalog.source()), ["unit", "a", "b"].map(unit)))
    });
    let (note, units) = match found.await {
        Ok(found) => found,
        Err(res) => return res,
    };
    let (title, about) = match units.map(|unit| unit.map(|u| u.name.as_str())) {
        [_, Some(a), Some(b)] => (
            format!("{a} vs {b}"),
            format!("{a} against {b}: cost, health, armor and damage over range side by side, and a simulated duel."),
        ),
        [_, Some(unit), None] | [_, None, Some(unit)] | [Some(unit), None, None] => (
            unit.to_string(),
            format!("{unit}: cost, health, armor, weapons and damage over range, by veterancy, cover and losses."),
        ),
        _ => (
            "Unit Encyclopedia".to_string(),
            "Every unit of the five armies: cost, health, armor, weapons and damage over range, and any two of \
             them compared."
                .to_string(),
        ),
    };
    let [unit, a, b] = units.map(|unit| unit.map_or("", |u| u.id.as_str()));
    let marks =
        [("<!--title-->", title.as_str()), ("<!--about-->", &about), ("<!--unit-->", unit), ("<!--a-->", a), ("<!--b-->", b)];
    page(marks.iter().fold(PAGE.replace("<!--note-->", note), |html, (mark, text)| html.replace(mark, &escape_html(text))))
}

/// JSON that only a new version of the site changes: a browser that has it is told so.
fn kept_json(headers: &HeaderMap, body: Bytes) -> Response {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hash = DefaultHasher::new();
    body.hash(&mut hash);
    let tag = format!("\"{:016x}\"", hash.finish());
    let known = headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok());
    // A proxy that compresses the answer marks the tag as weak.
    let same = known.is_some_and(|tags| tags.split(',').any(|t| t.trim().trim_start_matches("W/") == tag));
    let mut res = if same { StatusCode::NOT_MODIFIED.into_response() } else { asset(body, "application/json") };
    res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    if let Ok(tag) = HeaderValue::from_str(&tag) {
        res.headers_mut().insert(header::ETAG, tag);
    }
    res
}

async fn encyclopedia_units(State(st): State<Shared>, headers: HeaderMap) -> Response {
    let codex = st.cfg.codex;
    match blocking(move || Ok(codex.catalog().index())).await {
        Ok(index) => kept_json(&headers, index),
        Err(res) => res,
    }
}

async fn encyclopedia_unit(State(st): State<Shared>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    let codex = st.cfg.codex;
    let found = blocking(move || {
        let catalog = codex.catalog();
        Ok(catalog.find(&id).map(|at| catalog.stances(at)))
    });
    match found.await {
        Ok(Some(unit)) => kept_json(&headers, unit),
        Ok(None) => error(StatusCode::NOT_FOUND, "no such unit"),
        Err(res) => res,
    }
}

/// The duel that `query` asks for: `a` and `b`, `range` in whole metres or `closing`, and for
/// either side `vet_a`, `cover_a` and `models_a`.
fn asked_duel(catalog: &Catalog, query: &Pairs) -> Result<Duel, String> {
    let get = |key: &str| query.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str()).filter(|v| !v.is_empty());
    let number = |key: &str, least: u32, most: u32, usual: u32| match get(key).map(str::parse::<u32>) {
        None => Ok(usual),
        Some(Ok(n)) if (least..=most).contains(&n) => Ok(n),
        Some(_) => Err(format!("{key} is a whole number from {least} to {most}")),
    };
    let side = |side: &str| {
        let at = get(side).and_then(|id| catalog.find(id)).ok_or(format!("{side} is not a unit of the encyclopedia"))?;
        let unit = &catalog.units()[at];
        let cover = get(&format!("cover_{side}")).unwrap_or(COVERS[0].0);
        let models = unit.unit.models.max(1);
        Ok::<_, String>(Corner {
            unit: at,
            vet: number(&format!("vet_{side}"), 0, unit.max_vet().into(), 0)? as u8,
            cover: COVERS.iter().position(|(id, _)| *id == cover).ok_or(format!("cover_{side} is open, light or heavy"))?,
            models: number(&format!("models_{side}"), 1, models, models)?,
        })
    };
    let range = match get("range") {
        Some("closing") => None,
        _ => Some(number("range", *DUEL_RANGE.start(), *DUEL_RANGE.end(), 15)?),
    };
    Ok(Duel { sides: [side("a")?, side("b")?], range })
}

/// Ends the fights when nobody waits for them any more.
struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Two units fight twenty times. A duel somebody has asked for before is answered from memory;
/// a new one counts against the limits, waits for its turn and is stopped when it takes too long
/// or the visitor leaves.
async fn encyclopedia_duel(State(st): State<Shared>, headers: HeaderMap, peer: Peer, uri: Uri) -> Response {
    let answer = async {
        let ip = client_ip(&headers, peer.map(|p| p.0.0));
        let asked = st.readers.lock().unwrap_or_else(|e| e.into_inner()).attempt(ip, Instant::now());
        asked.map_err(|r| refused(&r, "too many requests; try again in a minute"))?;
        let query = query_pairs(&uri);
        let codex = st.cfg.codex;
        let (duel, known) = blocking(move || {
            let catalog = codex.catalog();
            Ok(asked_duel(catalog, &query).map(|duel| (duel, catalog.fought(&duel))))
        })
        .await?
        .map_err(|why| error(StatusCode::BAD_REQUEST, why))?;
        if let Some(report) = known {
            return Ok(report);
        }
        {
            let mut limiter = st.duellists.lock().unwrap_or_else(|e| e.into_inner());
            limiter.attempt(ip, Instant::now()).map_err(|r| refused(&r, "too many duels; try again in a minute"))?;
            limiter.saved(Instant::now());
        }
        let busy = || unavailable("the proving ground is busy; try again in a few seconds");
        let turn = tokio::time::timeout(DUEL_QUEUE, st.arena.clone().acquire_owned()).await;
        let turn = turn.map_err(|_| busy())?.map_err(|_| busy())?;
        let stop = StopOnDrop(Arc::default());
        let flag = stop.0.clone();
        let fight = tokio::task::spawn_blocking(move || {
            // Held until the fights are really over, not until somebody gives up on them.
            let _turn = turn;
            codex.catalog().fight(&duel, &flag)
        });
        match tokio::time::timeout(st.cfg.duel_timeout, fight).await {
            Ok(Ok(Ok(report))) => Ok(report),
            Ok(Ok(Err(e))) => Err(error(StatusCode::UNPROCESSABLE_ENTITY, e.to_string())),
            Ok(Err(e)) => Err(internal(e)),
            Err(_) => Err(unavailable("these two take too long to fight it out here; try another distance")),
        }
    };
    match answer.await {
        Ok(report) => {
            let mut res = asset(report, "application/json");
            res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            res
        }
        Err(res) => res,
    }
}

fn unavailable(msg: &str) -> Response {
    let mut res = error(StatusCode::SERVICE_UNAVAILABLE, msg);
    res.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static("5"));
    res
}

/// `text` as a site address: `http://` or `https://`, a host and maybe a port, nothing more.
pub fn parse_public_url(text: &str) -> Result<String, String> {
    let url = text.trim().trim_end_matches('/');
    let host = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"));
    if host.is_some_and(valid_host) { Ok(url.to_string()) } else { Err("give an address like https://poz2.org".into()) }
}

fn valid_host(host: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'[' | b']');
    !host.is_empty() && host.len() <= 255 && host.bytes().all(plain)
}

/// The site's address as the visitor knows it, without a trailing slash.
fn public_origin(st: &AppState, headers: &HeaderMap) -> String {
    if let Some(url) = &st.links.public_url {
        return url.clone();
    }
    let text = |name: HeaderName| headers.get(name).and_then(|v| v.to_str().ok());
    let Some(host) = text(header::HOST).filter(|h| valid_host(h)) else {
        return DEFAULT_PUBLIC_URL.into();
    };
    let local = ["localhost", "127.0.0.1", "[::1]"].iter().any(|l| {
        host.strip_prefix(l).is_some_and(|rest| rest.is_empty() || rest.starts_with(':'))
    });
    let scheme = match text(HeaderName::from_static("x-forwarded-proto")) {
        Some("http") => "http",
        None if local => "http",
        _ => "https",
    };
    format!("{scheme}://{host}")
}

fn query_pairs(uri: &Uri) -> Pairs {
    Query::<Pairs>::try_from_uri(uri).map(|q| q.0).unwrap_or_default()
}

/// A page of the linking flow. They hold one visitor's details, so nothing keeps them.
fn link_shell(status: StatusCode, panel: &str) -> Response {
    static LINK: LazyLock<String> = LazyLock::new(|| with_frame(LINK_HTML, "/link"));
    let mut res = page(LINK.replace("<!--panel-->", panel));
    *res.status_mut() = status;
    res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

/// Why a sign-in did not work, and the way back to the start.
fn link_problem(status: StatusCode, message: &str) -> Response {
    link_shell(status, &problem_panel("Steam not linked", message))
}

fn problem_panel(title: &str, message: &str) -> String {
    format!(
        r#"  <div class="page-head"><h1>{title}</h1></div>
  <section class="plate" aria-labelledby="problem-title">
    <h2 class="plate-title" id="problem-title"><span>What happened</span></h2>
    <p class="form-error" role="alert">{}</p>
    <div class="actions"><a class="btn btn-steel" href="/link">Start again</a></div>
  </section>"#,
        escape_html(message)
    )
}

/// `=1` on `/auth/steam`: the player wants to go by their Steam name.
const STEAM_NAME_FIELD: &str = "use_steam_name";

/// `path` with the key, the name and the proof of the key in its query.
fn link_query(path: &str, pubkey: &str, name: Option<&str>, proof: Option<&KeyProof>) -> String {
    let name = name.map(|n| format!("&name={}", steam::encode(n))).unwrap_or_default();
    let proof = proof.map(|p| format!("&ts={}&sig={}", p.ts, p.sig)).unwrap_or_default();
    format!("{path}?pubkey={}{name}{proof}", steam::encode(pubkey))
}

/// The display name in a link. The game's default name is the same as none.
fn asked_name(query: &Pairs) -> Option<String> {
    steam::single(query, "name").and_then(clean_name).filter(|n| !poz2_version::is_default_player_name(n))
}

/// Seconds since 1970.
fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The game's signature over a link, checked ([`poz2_version::link_proof_message`]).
struct KeyProof {
    ts: u64,
    /// 128 hex digits.
    sig: String,
}

/// The proof beside a key in the query. `None` without one: a key pasted by hand has none. A
/// proof that is there and does not hold, even half of one, is an error to show.
fn key_proof(query: &Pairs, pubkey: &str) -> Result<Option<KeyProof>, String> {
    if !query.iter().any(|(name, _)| name == "ts" || name == "sig") {
        return Ok(None);
    }
    let (Some(ts), Some(sig)) = (steam::single(query, "ts"), steam::single(query, "sig")) else {
        return Err("The key signature in this link is incomplete.".into());
    };
    let ts = ts.parse().map_err(|_| "The time in this link is not a number of seconds.")?;
    poz2_version::verify_link_proof(pubkey, ts, sig, unix_now())
        .map_err(|why| format!("This link does not prove your player key: {why}."))?;
    Ok(Some(KeyProof { ts, sig: sig.to_ascii_lowercase() }))
}

/// A link whose proof does not hold leads nowhere.
fn unproven_link(why: &str) -> Response {
    link_problem(
        StatusCode::BAD_REQUEST,
        &format!("{why} In the game, open Options and click Link Steam Account again to get a new link."),
    )
}

/// `=1` on `/auth/steam`: no key to link, the visitor wants to see their computers.
const DEVICES_FIELD: &str = "devices";

/// The way to the list of computers for somebody without the game at hand.
const MANAGE_DEVICES: &str = r#"  <section class="plate" aria-labelledby="manage-title">
    <h2 class="plate-title" id="manage-title"><span>Your computers</span></h2>
    <p>Lost a computer, or sold one? Sign in with the Steam account you linked to see every computer that can play as you, and remove the ones you no longer use. This works in any browser and links nothing new.</p>
    <div class="actions"><a class="btn btn-steel" href="/auth/steam?devices=1">Manage my computers</a></div>
  </section>
"#;

/// What the pages say about a key that came with a proof.
const KEY_PROVEN: &str = "    <p class=\"link-proven\" role=\"status\">Client key signature verified</p>\n";

/// Where a player arrives from the game with `?pubkey=...&name=...&ts=...&sig=...`, or pastes a
/// key.
///
/// The way to Steam is a plain link, not a form: browsers hold a form's redirects to
/// `form-action 'self'` and would block the step to Steam.
async fn link_page(State(st): State<Shared>, uri: Uri) -> Response {
    if st.ladder.is_none() {
        return not_found();
    }
    let query = query_pairs(&uri);
    let typed: String = steam::single(&query, "pubkey").unwrap_or("").trim().chars().take(128).collect();
    let pubkey = typed.to_ascii_lowercase();
    let proof = match key_proof(&query, &pubkey) {
        Ok(proof) => proof,
        Err(why) => return unproven_link(&why),
    };
    let name = asked_name(&query);
    let shown_name = escape_html(name.as_deref().unwrap_or(""));

    let id = if identity::valid_pubkey(&pubkey) { identity::player_id(&pubkey) } else { None };
    let mut panel = String::from("  <div class=\"page-head\"><h1>Link your Steam account</h1></div>\n");
    if let Some(id) = &id {
        // The Steam name is the default. A name chosen in the game is one more button; without
        // one a player linked before keeps theirs.
        let chosen = name.as_deref().filter(|n| identity::chosen_name(n, id));
        let sign_in = escape_html(&link_query("/auth/steam", &pubkey, chosen, proof.as_ref()));
        let (name_row, buttons) = if chosen.is_some() {
            (
                format!("<dt>Name in the game</dt><dd>{shown_name}</dd>"),
                format!(
                    r#"<a class="btn btn-brass" href="{sign_in}&amp;{STEAM_NAME_FIELD}=1">Sign in and use my Steam name</a> <a class="btn btn-steel" href="{sign_in}">Sign in as {shown_name}</a>"#
                ),
            )
        } else {
            (
                "<dt>Display name</dt><dd>Your Steam name, or the one you linked before</dd>".to_string(),
                format!(r#"<a class="btn btn-brass" href="{sign_in}">Sign in through Steam</a>"#),
            )
        };
        let proven = if proof.is_some() { KEY_PROVEN } else { "" };
        let tag = poz2_version::discriminator_from_player_id(id).unwrap_or_default();
        panel.push_str(&format!(
            r#"  <section class="plate" aria-labelledby="key-title">
    <h2 class="plate-title" id="key-title"><span>Your player key</span></h2>
    <dl class="facts">{name_row}<dt>Player ID</dt><dd><code>{id}</code> <span class="player-tag" title="These four digits come from the Player ID. They tell you apart from others of your name.">#{tag}</span></dd></dl>
{proven}    <p class="link-warning"><strong>Only continue if this Player ID is the one your own game shows.</strong> Signing in lets the computer with this key play as you, beside the ones you linked before. If somebody sent you this link, close the page.</p>
    <div class="actions">{buttons}</div>
  </section>
"#
        ));
    }
    let problem = if id.is_none() && !typed.is_empty() {
        "    <p class=\"form-error\" role=\"alert\">That is not a player key. It has 64 characters: digits and the letters a to f.</p>\n"
    } else {
        ""
    };
    let (title, button) = match id {
        Some(_) => ("Use another key or name", "Change"),
        None => ("Your player key", "Continue"),
    };
    let style = if id.is_some() { "btn-steel" } else { "btn-brass" };
    let howto = if id.is_none() {
        r#"    <div class="link-howto">
      <p><strong>Easiest way (no copying needed):</strong></p>
      <ol>
        <li>Open <strong>Platoon of Zeroes 2</strong> on your PC.</li>
        <li>Open <strong>Options</strong> (or <strong>Online &rarr; Automatch</strong>) and click <strong>Link Steam Account</strong>.</li>
        <li>Your browser opens this page with your <strong>POZ2 public key</strong> already filled in &mdash; then click the Steam sign-in button that appears.</li>
      </ol>
      <p class="gallery-note"><em>Note:</em> This is your local POZ2 player key (created automatically by the game), <strong>not</strong> a Steam password or Steam API key. You only need to paste it below if you are opening this page in a different browser.</p>
    </div>
"#
    } else {
        "    <p class=\"lede\">The game opens this page with both filled in. You can also paste another POZ2 public key here.</p>\n"
    };
    panel.push_str(&format!(
        r#"  <section class="plate" aria-labelledby="form-title">
    <h2 class="plate-title" id="form-title"><span>{title}</span></h2>
{howto}{problem}    <form action="/link" method="get">
      <div class="grid">
        <label class="field wide"><span class="label">POZ2 Public Key (64-character hex)</span><input name="pubkey" value="{}" maxlength="80" required autocomplete="off" spellcheck="false" placeholder="Filled automatically when opened from inside POZ2"></label>
        <label class="field wide"><span class="label">Display name <em>(optional; your Steam name if left empty)</em></span><input name="name" value="{shown_name}" maxlength="32" autocomplete="off"></label>
      </div>
      <div class="actions"><button class="btn {style}" type="submit">{button}</button></div>
    </form>
  </section>
"#,
        escape_html(&typed)
    ));
    panel.push_str(MANAGE_DEVICES);
    panel.push_str(LINK_ABOUT);
    let status = if problem.is_empty() { StatusCode::OK } else { StatusCode::BAD_REQUEST };
    link_shell(status, &panel)
}

/// Send the visitor to Steam to sign in.
async fn steam_start(State(st): State<Shared>, headers: HeaderMap, peer: Peer, uri: Uri) -> Response {
    if st.ladder.is_none() {
        return not_found();
    }
    let query = query_pairs(&uri);
    let pubkey = steam::single(&query, "pubkey").filter(|k| identity::valid_pubkey(k));
    let only_look = steam::single(&query, DEVICES_FIELD) == Some("1") && !query.iter().any(|(field, _)| field == "pubkey");
    if pubkey.is_none() && !only_look {
        return link_problem(StatusCode::BAD_REQUEST, "The player key is missing or is not 64 lower-case hex characters.");
    }
    let proof = match pubkey.map(|pubkey| key_proof(&query, pubkey)).transpose() {
        Ok(proof) => proof.flatten(),
        Err(why) => return unproven_link(&why),
    };
    let name = asked_name(&query);
    // Only our own page leads straight on. A link from anywhere else shows that page first, or
    // one click on a stranger's link would let the stranger's key play as the visitor.
    if headers.get("sec-fetch-site").is_some_and(|site| site != "same-origin") {
        let page = pubkey.map(|pubkey| link_query("/link", pubkey, name.as_deref(), proof.as_ref()));
        return Redirect::to(page.as_deref().unwrap_or("/link")).into_response();
    }
    let now = Instant::now();
    let ip = client_ip(&headers, peer.map(|p| p.0.0));
    if let Err(r) = st.linkers.lock().unwrap_or_else(|e| e.into_inner()).attempt(ip, now) {
        let mut res = link_problem(StatusCode::TOO_MANY_REQUESTS, "Too many sign-ins from your address. Try again in a few minutes.");
        res.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(r.retry_after_secs()));
        return res;
    }
    let origin = public_origin(&st, &headers);
    let state = match steam::new_state() {
        Ok(state) => state,
        Err(e) => return link_failure(e),
    };
    let return_to = steam::return_to(&origin, &state);
    let to = steam::sign_in_url(&origin, &return_to);
    let use_steam_name = steam::single(&query, STEAM_NAME_FIELD) == Some("1");
    let pending = Pending { pubkey_hex: pubkey.map(str::to_string), name, use_steam_name, key_proven: proof.is_some(), return_to };
    if !st.sign_ins.insert(state.clone(), pending, now) {
        return link_problem(StatusCode::SERVICE_UNAVAILABLE, "Too many people are signing in right now. Try again in a few minutes.");
    }
    let secure = if origin.starts_with("https://") { "; Secure" } else { "" };
    let cookie = format!(
        "{LINK_COOKIE}={state}; Path=/auth/steam; Max-Age={}; HttpOnly; SameSite=Lax{secure}",
        STATE_TTL.as_secs()
    );
    let no_store = (header::CACHE_CONTROL, "no-store".to_string());
    ([(header::SET_COOKIE, cookie), no_store], Redirect::to(&to)).into_response()
}

fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let all = headers.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok());
    all.flat_map(|v| v.split(';')).find_map(|pair| pair.trim().strip_prefix(name)?.strip_prefix('='))
}

fn link_failure(e: impl std::fmt::Display) -> Response {
    eprintln!("poz2-web: linking failed: {e}");
    link_problem(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong on our side. Your identity was not changed.")
}

/// How asking Steam about a sign-in, and recording it, came out.
enum SignInOutcome {
    Linked {
        linked: Box<Linked>,
        /// Relic did not answer everything, so the CoH2 record may be missing or old.
        relic_down: bool,
        steam_id: String,
    },
    /// Nothing was linked, because nothing was to be, or because the key was not taken. The account
    /// the visitor has, if any.
    NotLinked { why: Option<LinkRefusal>, account: Option<Box<Identity>>, steam_id: String },
    Refused,
    SteamDown(String),
}

/// Back from Steam: check the sign-in and link the key.
async fn steam_callback(State(st): State<Shared>, headers: HeaderMap, uri: Uri) -> Response {
    let Some(ladder) = st.ladder.clone() else {
        return not_found();
    };
    let query = query_pairs(&uri);
    let state = steam::single(&query, "state").unwrap_or("");
    let Some(pending) = st.sign_ins.take(state, Instant::now()) else {
        return link_problem(StatusCode::BAD_REQUEST, "This sign-in has expired or was already used.");
    };
    if cookie(&headers, LINK_COOKIE) != Some(state) {
        return link_problem(
            StatusCode::BAD_REQUEST,
            "This sign-in was not started in this browser, or a newer one replaced it. Cookies must be allowed for the few minutes it takes.",
        );
    }
    if steam::single(&query, "openid.mode") == Some("cancel") {
        return link_problem(StatusCode::BAD_REQUEST, "The Steam sign-in was cancelled.");
    }
    let Some(steam_id) = steam::claimed_steam_id(&query, &pending.return_to) else {
        return link_problem(StatusCode::BAD_REQUEST, "Steam's answer was incomplete or not meant for this sign-in.");
    };
    let links = st.links.clone();
    let key_proven = pending.key_proven;
    // A key that was pasted may be of any computer.
    let device_label = headers.get(header::USER_AGENT).and_then(|agent| agent.to_str().ok()).filter(|_| key_proven).and_then(device_label);
    let this_key = pending.pubkey_hex.clone();
    let done = tokio::task::spawn_blocking(move || -> std::io::Result<SignInOutcome> {
        match links.steam.check_authentication(&steam::check_request(&query)) {
            Ok(true) => {}
            Ok(false) => return Ok(SignInOutcome::Refused),
            Err(e) => return Ok(SignInOutcome::SteamDown(e)),
        }
        let account = |steam_id: &str| -> std::io::Result<Option<Box<Identity>>> {
            Ok(ladder.identities().read()?.of_steam(steam_id).cloned().map(Box::new))
        };
        let Some(pubkey_hex) = &pending.pubkey_hex else {
            return Ok(SignInOutcome::NotLinked { why: None, account: account(&steam_id)?, steam_id });
        };
        let mut relic_down = false;
        let standings = links.relic.standings(&steam_id).unwrap_or_else(|e| {
            eprintln!("poz2-web: linking without CoH2 standings: {e}");
            relic_down = true;
            None
        });
        let recent_matches: Vec<Coh2Match> = match standings.as_ref().and_then(|s| s.profile_id) {
            Some(profile_id) => links.relic.recent_matches(profile_id).unwrap_or_else(|e| {
                eprintln!("poz2-web: linking without CoH2 match history: {e}");
                relic_down = true;
                Vec::new()
            }),
            None => Vec::new(),
        };
        let sign_in = SignIn {
            pubkey_hex,
            name: pending.name.as_deref(),
            use_steam_name: pending.use_steam_name,
            steam_id: &steam_id,
            key_proven,
            device_label,
            standings: standings.as_ref(),
            recent_matches: &recent_matches,
            now_epoch_secs: unix_now(),
        };
        Ok(match ladder.identities().link(&sign_in)? {
            Ok(linked) => SignInOutcome::Linked { linked: Box::new(linked), relic_down, steam_id },
            Err(why) => SignInOutcome::NotLinked { why: Some(why), account: account(&steam_id)?, steam_id },
        })
    });
    let this_device = this_key.as_deref();
    match done.await {
        Ok(Ok(SignInOutcome::Linked { linked, relic_down, steam_id })) => {
            let panel = linked_panel(&linked, relic_down, key_proven);
            link_shell(StatusCode::OK, &(panel + &devices_panel(&st, &steam_id, &linked.identity, this_device)))
        }
        Ok(Ok(SignInOutcome::NotLinked { why, account, steam_id })) => {
            let devices = account.map(|account| devices_panel(&st, &steam_id, &account, None));
            match (why, devices) {
                // Whoever signs in with somebody else's key learns nothing but this.
                (Some(LinkRefusal::KeyTaken), _) => link_problem(
                    StatusCode::CONFLICT,
                    "This player key already belongs to another Steam account. Sign in with that account, or make a new key in the game.",
                ),
                (Some(LinkRefusal::Unproven), _) => link_problem(
                    StatusCode::CONFLICT,
                    "Your Steam account is linked already, and this page cannot tell whether the player key you pasted is yours. On the computer you want to add, open Options in the game and click Link Steam Account: that link proves it.",
                ),
                (Some(LinkRefusal::TooManyDevices), devices) => {
                    let why = format!(
                        "Your account has {} computers, and that is the most it can have. Remove one and link this one again.",
                        identity::MAX_DEVICES
                    );
                    link_shell(StatusCode::CONFLICT, &(problem_panel("This computer was not added", &why) + &devices.unwrap_or_default()))
                }
                (None, Some(devices)) => {
                    link_shell(StatusCode::OK, &format!("  <div class=\"page-head\"><h1>Your computers</h1></div>\n{devices}"))
                }
                (None, None) => link_problem(
                    StatusCode::NOT_FOUND,
                    "No player is linked to this Steam account. Open Options in the game and click Link Steam Account.",
                ),
            }
        }
        Ok(Ok(SignInOutcome::Refused)) => link_problem(StatusCode::FORBIDDEN, "Steam did not confirm this sign-in."),
        Ok(Ok(SignInOutcome::SteamDown(e))) => {
            eprintln!("poz2-web: Steam could not be asked: {e}");
            link_problem(StatusCode::BAD_GATEWAY, "Steam did not answer. Try again in a few minutes.")
        }
        Ok(Err(e)) => link_failure(e),
        Err(e) => link_failure(e),
    }
}

/// What to call the computer a browser runs on. The game opens the page in the browser of its own
/// computer.
fn device_label(user_agent: &str) -> Option<&'static str> {
    let kinds = [("Windows", "Windows PC"), ("Android", ""), ("iPhone", ""), ("iPad", ""), ("Macintosh", "Mac"), ("Linux", "Linux PC")];
    let (_, label) = kinds.into_iter().find(|(part, _)| user_agent.contains(part))?;
    Some(label).filter(|label| !label.is_empty())
}

/// The day of a time in seconds since 1970, or `unknown` for 0.
fn day(unix: u64, unknown: &str) -> String {
    if unix == 0 { unknown.to_string() } else { rfc3339(unix.cast_signed()).chars().take(10).collect() }
}

/// Every computer of `account`, each with a way to remove it, for the owner of the Steam account
/// who has just signed in. `this_key` is the one just linked.
fn devices_panel(st: &AppState, steam_id: &str, account: &Identity, this_key: Option<&str>) -> String {
    let devices = account.devices();
    let pass = st.passes.issue(steam_id, Instant::now()).unwrap_or_else(|e| {
        eprintln!("poz2-web: computers cannot be removed: {e}");
        None
    });
    let pass = pass.filter(|_| devices.len() > 1);
    let rows: String = devices
        .iter()
        .map(|device| {
            let id = escape_html(&device.id());
            let this = if this_key == Some(device.pubkey_hex.as_str()) { " <span class=\"tag verified\">This one</span>" } else { "" };
            // Two steps and no script: the button shows once the line is opened.
            let remove = pass.as_ref().map_or_else(String::new, |pass| {
                format!(
                    r#"<details class="device-remove"><summary>Remove</summary><form action="/link/devices/remove" method="post"><input type="hidden" name="pass" value="{pass}"><input type="hidden" name="device" value="{id}"><button class="btn btn-steel" type="submit">Remove this computer</button></form></details>"#
                )
            });
            format!(
                "<li class=\"device\"><div><strong>{}</strong>{this}<br><span class=\"device-facts\">Key ID <code>{id}</code> &middot; added {} &middot; {}</span></div>{remove}</li>\n",
                escape_html(&device.label),
                day(device.added_unix, "before we kept count"),
                if device.last_seen_unix == 0 { "not online yet".to_string() } else { format!("last online {}", day(device.last_seen_unix, "")) },
            )
        })
        .collect();
    let note = if devices.len() > 1 {
        "Each of these can play as you: same name and tag, same rating, friends and messages. Remove a computer that you lost or sold. It can come back only by signing in with your Steam account."
    } else {
        "The only computer that can play as you, so it cannot be removed. To add another one, open Options in the game there and click Link Steam Account."
    };
    format!(
        r#"
  <section class="plate" aria-labelledby="devices-title">
    <h2 class="plate-title" id="devices-title"><span>Linked computers</span></h2>
    <p>{note}</p>
    <ul class="devices">
{rows}    </ul>
  </section>"#
    )
}

#[derive(Deserialize)]
struct RemoveDevice {
    #[serde(default)]
    pass: String,
    #[serde(default)]
    device: String,
}

/// Take a computer off the account whose owner has just signed in.
async fn remove_device(
    State(st): State<Shared>,
    headers: HeaderMap,
    form: Result<axum::Form<RemoveDevice>, FormRejection>,
) -> Response {
    let Some(ladder) = st.ladder.clone() else {
        return not_found();
    };
    const EXPIRED: &str = "This page is too old, or was used already. Sign in again to see your computers.";
    let Ok(axum::Form(RemoveDevice { pass, device })) = form else {
        return link_problem(StatusCode::BAD_REQUEST, EXPIRED);
    };
    // The pass is proof enough; this spares it when a browser says that it comes from elsewhere.
    if headers.get("sec-fetch-site").is_some_and(|site| site != "same-origin") {
        return link_problem(StatusCode::FORBIDDEN, EXPIRED);
    }
    let Some(steam_id) = st.passes.take(&pass, Instant::now()) else {
        return link_problem(StatusCode::BAD_REQUEST, EXPIRED);
    };
    let owner = steam_id.clone();
    let done = tokio::task::spawn_blocking(move || {
        let removed = ladder.identities().remove_device(&owner, &device)?;
        let account = ladder.identities().read()?.of_steam(&owner).cloned();
        std::io::Result::Ok((removed, account))
    });
    let (removed, account) = match done.await {
        Ok(Ok(done)) => done,
        Ok(Err(e)) => return link_failure(e),
        Err(e) => return link_failure(e),
    };
    let (status, head) = match removed {
        Ok(_) => (
            StatusCode::OK,
            "  <div class=\"page-head\"><h1>Computer removed</h1></div>\n  <p class=\"link-proven\" role=\"status\">It can no longer play as you. Everything you played on it is still yours.</p>\n".to_string(),
        ),
        Err(RemoveRefusal::NotThere) => (StatusCode::CONFLICT, problem_panel("Nothing was removed", "That computer is not on your list any more.")),
        Err(RemoveRefusal::LastOne) => (
            StatusCode::CONFLICT,
            problem_panel("Nothing was removed", "That is the last computer that can play as you. Link another one first, or nobody could."),
        ),
    };
    let devices = account.map(|account| devices_panel(&st, &steam_id, &account, None)).unwrap_or_default();
    link_shell(status, &(head + &devices))
}

/// `1 match`, `2 matches`.
fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The confirmation.
fn linked_panel(linked: &Linked, relic_down: bool, key_proven: bool) -> String {
    let who = &linked.identity;
    let title = if linked.joined { "This computer is now linked" } else { "Steam account linked" };
    let mut notes = String::from(if key_proven { KEY_PROVEN } else { "" });
    if linked.joined {
        notes.push_str("    <p>It plays as the account you have already: same name and tag, same rating, friends and messages. Your other computers keep working.</p>\n");
    }
    let tagged = poz2_version::format_tag(&who.display_name, &who.pubkey_hex);
    // What the ladder calls them, and how to ask it for them.
    let known_as = if linked.name_shared || poz2_version::split_tag(&who.display_name).is_some() { &tagged } else { &who.display_name };
    if linked.name_shared {
        notes.push_str(&format!(
            "    <p>Other players are called {} too. Where that matters you show as <strong>{}</strong>, and friends can add you by that. Your rating and your matches are yours alone.</p>\n",
            escape_html(&who.display_name),
            escape_html(&tagged)
        ));
    }
    if relic_down {
        notes.push_str("    <p class=\"link-warning\">Relic's CoH2 service did not answer completely, so your CoH2 record may be missing or out of date. Link again later to refresh it.</p>\n");
    }
    let rank = match who.coh2_imported_rank {
        Some(rank) => format!("Rank {rank}{}", who.coh2_imported_elo.map(|elo| format!(" (starting Elo {elo:.0})")).unwrap_or_default()),
        None => "No ranking found".into(),
    };
    format!(
        r#"  <div class="page-head"><h1>{title}</h1></div>
  <section class="plate" aria-labelledby="linked-title">
    <h2 class="plate-title" id="linked-title"><span>Verified player</span></h2>
{notes}    <dl class="facts"><dt>Display name</dt><dd>{}</dd><dt>Your tag</dt><dd>{}</dd><dt>Verified Player ID</dt><dd><code>{}</code></dd><dt>Steam name</dt><dd>{}</dd><dt>Imported CoH2 rank</dt><dd>{rank}</dd><dt>Imported CoH2 record</dt><dd>{boards}, {matches}</dd></dl>
    <p>You can close this page and go straight back to the game.</p>
    <div class="actions"><a class="btn btn-brass" href="{}">View your player profile</a> <a class="btn btn-steel" href="/ladder">Live Ladder</a></div>
  </section>"#,
        escape_html(&who.display_name),
        escape_html(&tagged),
        escape_html(&who.player_id),
        escape_html(who.steam_name.as_deref().unwrap_or("Not available right now")),
        escape_html(&format!("/ladder?player={}", steam::encode(known_as))),
        boards = counted(who.coh2_boards.len(), "CoH2 board", "CoH2 boards"),
        matches = counted(who.coh2_recent_matches.len(), "recent CoH2 match", "recent CoH2 matches"),
    )
}

/// What anyone may know about a key: never the Steam ID.
async fn identity_status(State(st): State<Shared>, headers: HeaderMap, peer: Peer, uri: Uri) -> Response {
    let answer = async {
        let ladder = reading(&st, &headers, peer.map(|p| p.0.0))?;
        let query = query_pairs(&uri);
        let Some(pubkey) = steam::single(&query, "pubkey").filter(|k| identity::valid_pubkey(k)) else {
            return Err(error(StatusCode::BAD_REQUEST, "pubkey is 64 lower-case hex characters"));
        };
        let all = blocking(move || ladder.identities().read()).await?;
        // Of a computer that was added to an account: the account's.
        let active = all.account_of(pubkey);
        let account_key = active.map(|p| p.pubkey_hex.as_str()).filter(|key| identity::valid_pubkey(key)).unwrap_or(pubkey);
        let verified = active.is_some_and(|p| p.verified());
        Ok(json_no_store(json!({
            "linked": active.is_some(),
            "verified": verified,
            "revoked": active.is_none() && all.players.contains_key(pubkey),
            "account_key": account_key,
            "player_id": identity::player_id(account_key),
            "discriminator": poz2_version::discriminator_from_pubkey(account_key),
            "display_name": active.map(|p| &p.display_name),
            "steam_linked": verified,
            "steam_name": active.and_then(|p| p.steam_name.as_deref()),
            "coh2_imported_rank": active.and_then(|p| p.coh2_imported_rank),
            "coh2_imported_elo": active.and_then(|p| p.coh2_imported_elo),
        })))
    };
    answer.await.unwrap_or_else(|res: Response| res)
}

/// The project's GitHub issues, as last fetched: public already, so caches may hold them.
async fn github_issues(State(st): State<Shared>) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "public, max-age=60")],
        st.issues.json(),
    )
        .into_response()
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

    /// Milestone 65: the game's Report Bug button links to `/?build=..&map=..&army=..`,
    /// which leads to `/bugs`; the page must read all three and the form must have the fields they fill.
    #[test]
    fn m65_report_form_prefills_from_the_game_link() {
        assert!(APP_JS.contains(r#"["build", "map", "army"].forEach"#));
        assert!(APP_JS.contains("new URLSearchParams(location.search)"));
        for alias in ["west_german: \"OKW\"", "aef: \"USF\"", "german: \"Wehrmacht\""] {
            assert!(APP_JS.contains(alias), "{alias}");
        }
        for field in [r#"name="build""#, r#"name="map""#, r#"<select name="army">"#] {
            assert!(BUGS_HTML.contains(field), "{field}");
        }
        // Every army the game sends is a choice the server accepts.
        for army in ["Soviet", "Wehrmacht", "USF", "OKW", "British"] {
            assert!(ARMIES.contains(&army), "{army}");
        }
    }

    #[test]
    fn only_the_games_links_lead_to_the_form() {
        assert_eq!(report_link(Some("build=0.65.0-abc")).as_deref(), Some("/bugs?build=0.65.0-abc"));
        assert_eq!(
            report_link(Some("src=game&map=Road+to+Kharkov&army=OKW")).as_deref(),
            Some("/bugs?src=game&map=Road+to+Kharkov&army=OKW")
        );
        assert_eq!(report_link(Some("report=1")).as_deref(), Some("/bugs?report=1"));
        for other in [None, Some(""), Some("ref=map"), Some("mapping=1")] {
            assert_eq!(report_link(other), None, "{other:?}");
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
