//! The download and update-check counts, and the maintainers' statistics made of them and of
//! `poz2-server`'s numbers.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header};
use http_body_util::BodyExt;
use poz2_web::github::IssueBoard;
use poz2_web::http::site_with_metrics;
use poz2_web::metrics::{ReleaseSource, WEB_METRICS_FILE};
use poz2_web::{AppConfig, Ladder, LinkConfig, Store, UpdateConfig, WebMetrics};
use serde_json::{Value, json};
use tower::ServiceExt;

const TOKEN: &str = "test-token-0123456789abcdef-not-a-secret";
/// More than one chunk of the stream.
const LINUX_LEN: usize = 200_000;
const PAGES: [&str; 2] = ["/admin/stats", "/api/admin/stats"];

static SEQ: AtomicU32 = AtomicU32::new(0);

/// The site with a release, and a folder for the server's file.
struct Site {
    root: PathBuf,
    metrics: Arc<WebMetrics>,
    app: Router,
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Site {
    fn new(token_on: bool) -> Self {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("poz2-web-stats-{}-{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["bugs", "releases", "server"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        let releases = root.join("releases");
        std::fs::write(releases.join("linux-build"), vec![7; LINUX_LEN]).unwrap();
        std::fs::write(releases.join("windows-build"), b"MZ").unwrap();
        let manifest = json!({ "version": "0.97.0", "platforms": {
            "linux": { "file": "linux-build" }, "windows": { "file": "windows-build" } } });
        std::fs::write(releases.join("manifest.json"), manifest.to_string()).unwrap();
        let updates = token_on.then(|| UpdateConfig::new(&releases, TOKEN).unwrap());
        let store = Store::open(root.join("bugs")).unwrap();
        let metrics = Arc::new(WebMetrics::open(store.root()));
        let issues = Arc::new(IssueBoard::open(store.root()));
        let ladder = Some(Ladder::new(&root.join("server")));
        let app = site_with_metrics(store, AppConfig::default(), updates, ladder, None, LinkConfig::default(), issues, metrics.clone());
        Site { root, metrics, app }
    }

    async fn ask(&self, method: &str, uri: &str, headers: &[(&str, &str)]) -> (StatusCode, HeaderMap, String) {
        let mut req = Request::builder().method(method).uri(uri);
        for (name, value) in headers {
            req = req.header(*name, *value);
        }
        let res = self.app.clone().oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
        let (status, headers) = (res.status(), res.headers().clone());
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, headers, String::from_utf8_lossy(&bytes).into_owned())
    }

    async fn stats(&self) -> Value {
        let (status, headers, body) = self.ask("GET", "/api/admin/stats", &[("x-poz2-update-token", TOKEN)]).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        serde_json::from_str(&body).unwrap()
    }

    fn write_server_file(&self, text: &str) {
        std::fs::write(self.root.join("server/server_metrics.json"), text).unwrap();
    }
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64
}

/// The day `ago` days before today.
fn day(ago: i64) -> String {
    poz2_web::time::rfc3339(now() - ago * 86_400)[..10].to_string()
}

/// What `poz2-server` writes, last `age` seconds ago, with something in it that must not get out.
fn server_file(age: i64) -> String {
    json!({
        "schema": "poz2.server-metrics.v1", "updated_unix": now() - age, "secret": "do-not-show",
        "current_online": 3, "current_online_by_version": { "0.97.0": 2, "<b>odd</b>": 1 },
        "active_players": { "day": day(0), "dau": 11, "wau": 22, "mau": 33 },
        "active_players_daily": { day(0): 11, day(1): 9, day(8): 7 },
        "versions_daily": { day(0): { "0.96.2": 4, "0.97.0": 6, "0.100.0": 1 } },
        "peak_concurrent_daily": { day(0): 5, day(1): 6 },
        "matches_completed_daily": {
            day(0): { "automatch": { "1v1": 2, "4v4": 1 }, "custom": { "2v2": 1 } },
            day(1): { "automatch": { "1v1": 3 } },
            day(8): { "automatch": { "1v1": 40 } } },
        "totals": { "since": day(8), "player_days": 27, "peak_concurrent": 8, "peak_concurrent_day": day(8),
            "matches_completed": { "automatch": { "1v1": 45, "4v4": 1 }, "custom": { "2v2": 1 } } }
    })
    .to_string()
}

struct Fake;

impl ReleaseSource for Fake {
    fn releases(&self) -> Result<Vec<u8>, String> {
        let list = json!([
            { "tag_name": "v0.97.0", "published_at": "2026-12-30T00:00:00Z", "assets": [
                { "name": "poz2-client-0.97.0-abc1234-linux", "download_count": 10 },
                { "name": "poz2-client-0.97.0-abc1234-windows.exe", "download_count": 20 },
                { "name": "SHA256SUMS", "download_count": 500 }] },
            { "tag_name": "v0.96.2", "published_at": "2026-12-29T00:00:00Z", "assets": [
                { "name": "PlatoonOfZeroes2-Windows-x64-v0.96.2.zip", "download_count": 5 }] }]);
        Ok(list.to_string().into_bytes())
    }
}

#[tokio::test]
async fn without_the_token_the_statistics_do_not_exist() {
    let site = Site::new(true);
    site.write_server_file(&server_file(0));
    let (_, unknown_headers, unknown) = site.ask("GET", "/no/such/page", &[]).await;
    let bearer = format!("Bearer {TOKEN}");
    let basic = format!("Basic {TOKEN}");
    let longer = format!("Bearer {TOKEN}x");
    let wrong: [&[(&str, &str)]; 9] = [
        &[],
        &[("x-poz2-update-token", "")],
        &[("x-poz2-update-token", "wrong-token-0123456789abcdef")],
        &[("x-poz2-update-token", TOKEN), ("x-poz2-update-token", TOKEN)],
        &[("authorization", TOKEN)],
        &[("authorization", &basic)],
        &[("authorization", &longer)],
        &[("authorization", "Bearer ")],
        &[("authorization", &bearer), ("authorization", &bearer)],
    ];
    for uri in PAGES {
        for headers in wrong {
            let (status, answered, body) = site.ask("GET", uri, headers).await;
            assert_eq!((status, &body, &answered), (StatusCode::NOT_FOUND, &unknown, &unknown_headers), "{uri} {headers:?}");
        }
        for method in ["POST", "PUT", "DELETE", "OPTIONS"] {
            let (status, _, body) = site.ask(method, uri, &[("x-poz2-update-token", TOKEN)]).await;
            assert_eq!((status, &body), (StatusCode::NOT_FOUND, &unknown), "{method} {uri}");
        }
        assert_eq!(site.ask("GET", &format!("{uri}?token={TOKEN}"), &[]).await.0, StatusCode::NOT_FOUND);
        for name in ["x-poz2-update-token", "x-opencoh2-update-token"] {
            assert_eq!(site.ask("GET", uri, &[(name, TOKEN)]).await.0, StatusCode::OK, "{uri}");
        }
        assert_eq!(site.ask("GET", uri, &[("authorization", &bearer)]).await.0, StatusCode::OK, "{uri}");
    }
    // The public pages do not give it away, and the releases still want their own header.
    for uri in ["/", "/ladder", "/link", "/bugs", "/app.js", "/ladder.js"] {
        assert!(!site.ask("GET", uri, &[]).await.2.contains("admin/stats"), "{uri}");
    }
    assert_eq!(site.ask("GET", "/api/update/manifest", &[("authorization", &bearer)]).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn without_a_token_file_there_are_no_statistics() {
    let site = Site::new(false);
    let unknown = site.ask("GET", "/no/such/page", &[]).await;
    let bearer = format!("Bearer {TOKEN}");
    for uri in PAGES {
        for headers in [&[][..], &[("x-poz2-update-token", TOKEN)], &[("authorization", &bearer)], &[("authorization", "Bearer ")]] {
            assert_eq!(site.ask("GET", uri, headers).await, unknown, "{uri}");
        }
    }
}

#[tokio::test]
async fn whole_downloads_and_update_checks_count_and_nobody_is_written_down() {
    let site = Site::new(true);
    let browser = [("user-agent", "Mozilla/5.0 (X11; Linux) SecretBrowser"), ("x-real-ip", "203.0.113.77")];
    let bytes = site.ask("GET", "/download/linux", &browser).await.2;
    assert!(!bytes.is_empty());
    site.ask("GET", "/download/windows", &browser).await;
    site.ask("GET", "/download/windows", &[]).await;
    site.ask("HEAD", "/download/linux", &[]).await;
    site.ask("GET", "/download/macos", &[]).await;
    // Somebody who gives up after the first chunk.
    let req = Request::get("/download/linux").body(Body::empty()).unwrap();
    let mut body = site.app.clone().oneshot(req).await.unwrap().into_body();
    assert!(body.frame().await.unwrap().unwrap().data_ref().unwrap().len() < LINUX_LEN);
    drop(body);

    site.ask("GET", "/download/manifest.json", &browser).await;
    site.ask("GET", "/download/manifest.json", &[("user-agent", "poz2-client/0.96.2+abc1234.t0123456789ab")]).await;
    site.ask("GET", "/download/manifest.json", &[("user-agent", "poz2-client/0.97.0 (windows)")]).await;
    site.ask("HEAD", "/download/manifest.json", &[("user-agent", "poz2-client/0.97.0 (windows)")]).await;
    site.ask("GET", "/download/manifest.json.sig", &[]).await;

    let stats = site.stats().await;
    let downloads = &stats["downloads"];
    assert_eq!(downloads["site"], json!({ "linux": 1, "windows": 2, "total": 3 }));
    assert_eq!(downloads["by_release"][0]["version"], "0.97.0");
    assert_eq!(downloads["by_release"][0]["site"], downloads["site"]);
    assert_eq!(downloads["daily"], json!([{ "day": day(0), "linux": 1, "windows": 2, "total": 3 }]));
    let checks = &stats["update_checks"];
    assert_eq!((&checks["today"], &checks["last_7_days"], &checks["total"]), (&json!(3), &json!(3), &json!(3)));
    let clients = json!([
        { "version": "0.97.0", "linux": 0, "windows": 1, "unknown": 0 },
        { "version": "0.96.2", "linux": 0, "windows": 0, "unknown": 1 }]);
    assert_eq!(checks["clients_today"], clients);

    site.metrics.save().unwrap();
    let kept = std::fs::read_to_string(site.root.join("bugs").join(WEB_METRICS_FILE)).unwrap();
    for private in ["203.0.113.77", "Mozilla", "SecretBrowser", "abc1234", TOKEN] {
        assert!(!kept.contains(private), "{private} in {kept}");
    }
}

/// Over a real connection, where the server stops asking the body once it has the promised length.
#[tokio::test]
async fn a_download_over_the_wire_counts_once() {
    use std::io::{Read, Write};
    let site = Site::new(true);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = site.app.clone();
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    let fetch = move || {
        let mut stream = std::net::TcpStream::connect(address).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        stream.write_all(b"GET /download/linux HTTP/1.1\r\nhost: localhost\r\nconnection: close\r\n\r\n").unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).unwrap();
        answer
    };
    let answer = tokio::task::spawn_blocking(fetch).await.unwrap();
    assert!(answer.len() > LINUX_LEN);
    assert_eq!(site.stats().await["downloads"]["site"]["linux"], 1);
    server.abort();
}

#[tokio::test]
async fn the_report_puts_the_site_github_and_the_server_together() {
    let site = Site::new(true);
    site.write_server_file(&server_file(5));
    site.metrics.refresh_github(&Fake).unwrap();
    site.ask("GET", "/download/windows", &[]).await;
    let stats = site.stats().await;
    let releases = json!([
        { "version": "0.97.0", "site": { "linux": 0, "windows": 1, "total": 1 }, "github": { "linux": 10, "windows": 20, "total": 30 }, "total": 31 },
        { "version": "0.96.2", "site": { "linux": 0, "windows": 0, "total": 0 }, "github": { "linux": 0, "windows": 5, "total": 5 }, "total": 5 }]);
    assert_eq!(stats["downloads"]["by_release"], releases);
    assert_eq!(stats["downloads"]["total"], 36);
    let server = &stats["server"];
    assert_eq!((&server["stale"], &server["online_now"]), (&json!(false), &json!(3)));
    assert_eq!(server["active"], json!({ "day": day(0), "dau": 11, "wau": 22, "mau": 33 }));
    assert_eq!((&server["peak_today"], &server["peak_all_time"]["players"]), (&json!(5), &json!(8)));
    let versions: Vec<&str> = server["versions_today"].as_array().unwrap().iter().map(|v| v["version"].as_str().unwrap()).collect();
    assert_eq!(versions, ["0.100.0", "0.97.0", "0.96.2"], "newest first, by number");
    assert_eq!(server["matches"]["today"], json!({ "automatch": { "1v1": 2, "4v4": 1 }, "custom": { "2v2": 1 } }));
    assert_eq!(server["matches"]["last_7_days"]["automatch"]["1v1"], 5, "eight days ago is not in it");
    assert_eq!(server["matches"]["total"]["automatch"]["1v1"], 45);
    assert_eq!(server["daily"].as_array().unwrap().len(), 9, "days without anybody are there too");
    assert!(!stats.to_string().contains("do-not-show"));

    let (status, headers, html) = site.ask("GET", "/admin/stats", &[("x-poz2-update-token", TOKEN)]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert!(headers.contains_key(header::CONTENT_SECURITY_POLICY));
    assert!(headers[header::CONTENT_TYPE].to_str().unwrap().starts_with("text/html"));
    for text in ["/app.css", "Online now</dt><dd>3<", "7 days (WAU)</dt><dd>22<", "All downloads</dt><dd>36<", "&lt;b&gt;odd&lt;/b&gt;"] {
        assert!(html.contains(text), "{text}");
    }
    for text in ["<b>odd", "do-not-show", "<!--", TOKEN] {
        assert!(!html.contains(text), "{text}");
    }
}

#[tokio::test]
async fn a_server_that_is_down_or_unreadable_does_not_hide_the_rest() {
    let site = Site::new(true);
    site.ask("GET", "/download/linux", &[]).await;
    for text in [None, Some("{\"schema\":"), Some("{\"schema\":\"poz2.server-metrics.v9\"}")] {
        if let Some(text) = text {
            site.write_server_file(text);
        }
        let stats = site.stats().await;
        assert_eq!(stats["server"], Value::Null);
        assert!(stats["server_note"].as_str().unwrap().contains("server_metrics.json"), "{stats}");
        assert_eq!(stats["downloads"]["total"], 1);
        assert_eq!(site.ask("GET", "/admin/stats", &[("x-poz2-update-token", TOKEN)]).await.0, StatusCode::OK);
    }
    site.write_server_file(&server_file(3600));
    let server = &site.stats().await["server"];
    assert_eq!((&server["stale"], &server["online_now"]), (&json!(true), &Value::Null), "nobody knows who is online");
    assert_eq!(server["online_by_version"], json!([]));
    assert_eq!(server["active"]["mau"], 33);
}

#[tokio::test]
async fn the_command_line_prints_the_same_report() {
    let site = Site::new(true);
    site.write_server_file(&server_file(5));
    site.metrics.refresh_github(&Fake).unwrap();
    site.ask("GET", "/download/linux", &[]).await;
    site.metrics.save().unwrap();
    let run = |data: &Path| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_poz2-web"));
        command.arg("stats").arg("--data-dir").arg(data).arg("--ladder-dir").arg(site.root.join("server")).output().unwrap()
    };
    let out = run(&site.root.join("bugs"));
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let mut printed: Value = serde_json::from_slice(&out.stdout).unwrap();
    let mut served = site.stats().await;
    printed["generated_at"] = Value::Null;
    served["generated_at"] = Value::Null;
    assert_eq!(printed, served);
    // Looking changes nothing, also where there is nothing yet.
    let empty = site.root.join("nothing");
    assert!(run(&empty).status.success());
    assert!(!empty.exists());
    std::fs::write(site.root.join("bugs").join(WEB_METRICS_FILE), "{").unwrap();
    assert!(!run(&site.root.join("bugs")).status.success());
}
