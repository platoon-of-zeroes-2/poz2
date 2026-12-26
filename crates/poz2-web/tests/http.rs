//! HTTP integration tests: the real router, driven in-process.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use poz2_web::{AppConfig, Ladder, Limits, Status, Store, UpdateConfig, router, router_with_updates, site};
use http_body_util::BodyExt;
use serde_json::Value;
use tower::ServiceExt;

/// A valid 1x1 PNG.
const PNG_1X1: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0,
    0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

const BOUNDARY: &str = "----poz2testboundary";

static SEQ: AtomicU32 = AtomicU32::new(0);

fn temp_root() -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "poz2-web-it-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&p);
    p
}

fn app(root: &PathBuf, limits: Limits) -> Router {
    router(
        Store::open(root).unwrap(),
        AppConfig {
            limits,
            ..AppConfig::default()
        },
    )
}

enum Part<'a> {
    Text(&'a str, &'a str),
    File(&'a str, &'a str, &'a str, &'a [u8]),
}

fn multipart(parts: &[Part]) -> Vec<u8> {
    let mut body = Vec::new();
    for p in parts {
        body.extend_from_slice(format!("--{BOUNDARY}\r\n").as_bytes());
        match p {
            Part::Text(name, value) => {
                body.extend_from_slice(
                    format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
                        .as_bytes(),
                );
            }
            Part::File(name, filename, ctype, bytes) => {
                body.extend_from_slice(
                    format!(
                        "Content-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"\r\nContent-Type: {ctype}\r\n\r\n"
                    )
                    .as_bytes(),
                );
                body.extend_from_slice(bytes);
                body.extend_from_slice(b"\r\n");
            }
        }
    }
    body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
    body
}

fn base_fields<'a>() -> Vec<Part<'a>> {
    vec![
        Part::Text("reporter", "Sgt. Tester"),
        Part::Text("category", "Gameplay / Combat"),
        Part::Text("severity", "Major"),
        Part::Text("army", "Soviet"),
        Part::Text("map", "Langres"),
        Part::Text("build", "m61-test"),
        Part::Text("title", "Sniper shoots through the church wall"),
        Part::Text("description", "Line 1\nLine 2 <script>alert(1)</script>"),
        Part::Text("expected", "Wall blocks the shot"),
        Part::Text("website", ""),
    ]
}

async fn post(app: &Router, ip: &str, parts: &[Part<'_>]) -> (StatusCode, Value) {
    let req = Request::post("/api/reports")
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .header("x-real-ip", ip)
        .body(Body::from(multipart(parts)))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn get(app: &Router, uri: &str) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let res = app
        .clone()
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let bytes = res.into_body().collect().await.unwrap().to_bytes().to_vec();
    (status, headers, bytes)
}

#[tokio::test]
async fn valid_report_with_png_round_trips() {
    let root = temp_root();
    let app = app(&root, Limits::default());
    let mut parts = base_fields();
    parts.push(Part::File("files", "my shot (1).png", "image/png", PNG_1X1));
    parts.push(Part::File(
        "files",
        "../../warnings.log",
        "text/plain",
        b"GAME -- crash at tick 42\n",
    ));
    let (status, body) = post(&app, "203.0.113.10", &parts).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], true);
    assert_eq!(body["id"], "RPT-0001");

    // Stored atomically: report.json present, no temp files left.
    let dir = root.join("RPT-0001");
    assert!(dir.join("report.json").is_file());
    let leftovers = std::fs::read_dir(&dir)
        .unwrap()
        .chain(std::fs::read_dir(dir.join("attachments")).unwrap())
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
        .count();
    assert_eq!(leftovers, 0);
    assert_eq!(
        std::fs::read(dir.join("attachments/1-my_shot__1_.png")).unwrap(),
        PNG_1X1
    );
    assert!(dir.join("attachments/2-warnings.log").is_file());

    // Listed newest first, with no reporter address anywhere.
    let (status, _, bytes) = get(&app, "/api/reports").await;
    assert_eq!(status, StatusCode::OK);
    let list: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(list.as_array().unwrap().len(), 1);
    let r = &list[0];
    assert_eq!(r["id"], "RPT-0001");
    assert_eq!(r["status"], "new");
    assert_eq!(r["reporter"], "Sgt. Tester");
    assert_eq!(r["title"], "Sniper shoots through the church wall");
    assert_eq!(r["attachments"][0]["filename"], "1-my_shot__1_.png");
    assert_eq!(r["attachments"][0]["is_image"], true);
    assert_eq!(r["attachments"][1]["is_image"], false);
    assert!(
        !String::from_utf8_lossy(&bytes).contains("203.0.113.10"),
        "the reporter's address leaked"
    );

    let (status, _, bytes) = get(&app, "/api/reports?status=fixed").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes)
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        0
    );
    let (status, _, _) = get(&app, "/api/reports?status=bogus").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _, bytes) = get(&app, "/api/reports/RPT-0001").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap()["map"],
        "Langres"
    );

    // The image is served inline with nosniff and a locked-down CSP.
    let (status, h, bytes) = get(&app, "/attachments/RPT-0001/1-my_shot__1_.png").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, PNG_1X1);
    assert_eq!(h[header::CONTENT_TYPE], "image/png");
    assert_eq!(h[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert!(
        h[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .starts_with("default-src 'none'")
    );
    assert!(
        h[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .starts_with("inline")
    );

    // Logs download as attachments.
    let (status, h, _) = get(&app, "/attachments/RPT-0001/2-warnings.log").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        h[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .starts_with("attachment")
    );
    assert_eq!(h[header::X_CONTENT_TYPE_OPTIONS], "nosniff");

    // Page and health.
    let (status, h, bytes) = get(&app, "/bugs").await;
    assert_eq!(status, StatusCode::OK);
    assert!(String::from_utf8_lossy(&bytes).contains("POZ2"));
    assert!(
        h[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .contains("script-src 'self'")
    );
    let (status, _, bytes) = get(&app, "/healthz").await;
    assert_eq!(status, StatusCode::OK);
    let health: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        health,
        serde_json::json!({"ok": true, "service": "poz2-web"})
    );

    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn disguised_image_is_rejected() {
    let root = temp_root();
    let app = app(&root, Limits::default());
    for (name, ctype, bytes) in [
        (
            "cute.png",
            "image/png",
            &b"<html><script>alert(document.cookie)</script></html>"[..],
        ),
        (
            "vector.svg",
            "image/svg+xml",
            &b"<svg xmlns='http://www.w3.org/2000/svg' onload='alert(1)'/>"[..],
        ),
        (
            "setup.exe",
            "application/octet-stream",
            &b"MZ\x90\x00\x03\x00"[..],
        ),
    ] {
        let mut parts = base_fields();
        parts.push(Part::File("files", name, ctype, bytes));
        let (status, body) = post(&app, "203.0.113.11", &parts).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{name}: {body}");
        assert_eq!(body["ok"], false);
    }
    assert_eq!(
        Store::open(&root).unwrap().list(None).unwrap().len(),
        0,
        "nothing stored"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn path_traversal_is_refused() {
    let root = temp_root();
    let app = app(&root, Limits::default());
    let mut parts = base_fields();
    parts.push(Part::File("files", "shot.png", "image/png", PNG_1X1));
    let (status, _) = post(&app, "203.0.113.12", &parts).await;
    assert_eq!(status, StatusCode::OK);
    std::fs::write(root.join("secret.txt"), "top secret").unwrap();

    for uri in [
        "/attachments/RPT-0001/..%2Freport.json",
        "/attachments/RPT-0001/..%2F..%2Fsecret.txt",
        "/attachments/RPT-0001/../report.json",
        "/attachments/..%2FRPT-0001/1-shot.png",
        "/attachments/RPT-0001/%2E%2E",
        "/attachments/RPT-0001/report.json",
        "/attachments/RPT-0001/1-shot.png%00.html",
        "/api/reports/..%2Fsecret.txt",
    ] {
        let (status, _, bytes) = get(&app, uri).await;
        assert_ne!(status, StatusCode::OK, "{uri}");
        assert!(
            !String::from_utf8_lossy(&bytes).contains("top secret"),
            "{uri}"
        );
    }
    let (status, _, _) = get(&app, "/attachments/RPT-0001/1-shot.png").await;
    assert_eq!(status, StatusCode::OK);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn honeypot_drops_silently() {
    let root = temp_root();
    let app = app(&root, Limits::default());
    let mut parts: Vec<Part> = base_fields()
        .into_iter()
        .filter(|p| !matches!(p, Part::Text("website", _)))
        .collect();
    parts.push(Part::Text("website", "http://spam.example"));
    let (status, body) = post(&app, "203.0.113.13", &parts).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, serde_json::json!({"ok": true, "id": "RPT-0000"}));
    let entries = std::fs::read_dir(&root).unwrap().count();
    assert_eq!(entries, 0, "the honeypot must not create anything");
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn burst_from_one_address_gets_429() {
    let root = temp_root();
    let limits = Limits {
        per_ip: 3,
        per_ip_window: Duration::from_secs(900),
        ..Limits::default()
    };
    let app = app(&root, limits);
    for _ in 0..3 {
        let (status, _) = post(&app, "198.51.100.20", &base_fields()).await;
        assert_eq!(status, StatusCode::OK);
    }
    let (status, body) = post(&app, "198.51.100.20", &base_fields()).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(body["ok"], false);
    let (status, _) = post(&app, "198.51.100.21", &base_fields()).await;
    assert_eq!(status, StatusCode::OK, "another address still gets through");
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn global_cap_gets_429() {
    let root = temp_root();
    let limits = Limits {
        global: 2,
        ..Limits::default()
    };
    let app = app(&root, limits);
    for n in 0..2 {
        let (status, _) = post(&app, &format!("198.51.100.{}", 30 + n), &base_fields()).await;
        assert_eq!(status, StatusCode::OK);
    }
    let (status, _) = post(&app, "198.51.100.99", &base_fields()).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn oversized_body_gets_413() {
    let root = temp_root();
    let app = router(
        Store::open(&root).unwrap(),
        AppConfig {
            max_body_bytes: 64 * 1024,
            ..AppConfig::default()
        },
    );
    let big = vec![b'a'; 128 * 1024];
    let mut parts = base_fields();
    parts.push(Part::File("files", "big.log", "text/plain", &big));
    let (status, body) = post(&app, "203.0.113.14", &parts).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{body}");

    // (The request above carries no Content-Length, so the limit applied while streaming.)
    // A declared Content-Length over the limit is refused before the body is read.
    let req = Request::post("/api/reports")
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .header(header::CONTENT_LENGTH, "999999999")
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn missing_fields_and_bad_choices_are_400() {
    let root = temp_root();
    let app = app(&root, Limits::default());
    let parts = vec![
        Part::Text("category", "Other"),
        Part::Text("severity", "Major"),
        Part::Text("title", "x"),
    ];
    let (status, body) = post(&app, "203.0.113.15", &parts).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let mut parts = base_fields();
    parts.retain(|p| !matches!(p, Part::Text("category", _)));
    parts.push(Part::Text("category", "<b>Hacks</b>"));
    let (status, _) = post(&app, "203.0.113.15", &parts).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn cli_style_update_is_visible_over_http() {
    let root = temp_root();
    let app = app(&root, Limits::default());
    let (status, _) = post(&app, "203.0.113.16", &base_fields()).await;
    assert_eq!(status, StatusCode::OK);
    let store = Store::open(&root).unwrap();
    store
        .update("RPT-0001", |r| {
            r.status = Status::Fixed;
            r.bug_id = Some("BUG-179".into());
            r.fixed_in = Some("0f25430".into());
            r.triage_note = Some("Walls now block sniper rounds".into());
        })
        .unwrap()
        .unwrap();
    let (_, _, bytes) = get(&app, "/api/reports?status=fixed").await;
    let list: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(list[0]["bug_id"], "BUG-179");
    assert_eq!(list[0]["fixed_in"], "0f25430");
    assert_eq!(list[0]["triage_note"], "Walls now block sniper rounds");
    std::fs::remove_dir_all(root).unwrap();
}

// ---- Milestone 67: token-gated client release distribution ----

const TEST_TOKEN: &str = "test-token-0123456789abcdef-not-a-secret";
const LINUX_BYTES: &[u8] = b"\x7fELF fake linux client build \x00\x01\x02 end";
const WINDOWS_BYTES: &[u8] = b"MZ fake windows client build \x00\xff end";

/// A bug store plus a releases folder with a manifest and two fake builds.
fn release_app(token_on: bool) -> (Router, PathBuf, PathBuf) {
    let root = temp_root();
    let releases = temp_root();
    std::fs::create_dir_all(&releases).unwrap();
    std::fs::write(releases.join("poz2-client-linux"), LINUX_BYTES).unwrap();
    std::fs::write(releases.join("poz2-client-windows.exe"), WINDOWS_BYTES).unwrap();
    let manifest = serde_json::json!({
        "version": "0.66.0",
        "commit": "abc1234",
        "platforms": {
            "linux": { "file": "poz2-client-linux", "size": LINUX_BYTES.len(), "sha256": "x" },
            "windows": { "file": "poz2-client-windows.exe", "size": WINDOWS_BYTES.len(), "sha256": "y" }
        }
    });
    std::fs::write(releases.join("manifest.json"), manifest.to_string()).unwrap();
    let updates = token_on.then(|| UpdateConfig::new(&releases, TEST_TOKEN).unwrap());
    let app = router_with_updates(Store::open(&root).unwrap(), AppConfig::default(), updates);
    (app, root, releases)
}

async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let mut req = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        req = req.header("X-OpenCoH2-Update-Token", t);
    }
    let res = app
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let bytes = res.into_body().collect().await.unwrap().to_bytes().to_vec();
    (status, headers, bytes)
}

fn cleanup(root: PathBuf, releases: PathBuf) {
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(releases);
}

#[tokio::test]
async fn m67_update_endpoints_404_without_the_right_token() {
    let (app, root, releases) = release_app(true);
    // The 404 an unknown path answers: every refusal must be byte-identical to it.
    let (unknown_status, _, unknown_body) = send(&app, "GET", "/api/nothing-here", None).await;
    assert_eq!(unknown_status, StatusCode::NOT_FOUND);
    for uri in [
        "/api/update/manifest",
        "/api/update/signature",
        "/api/update/download/linux",
        "/api/update/download/windows",
    ] {
        for token in [None, Some(""), Some("wrong-token-0123456789abcdef"), Some(&TEST_TOKEN[1..])] {
            let (status, _, body) = send(&app, "GET", uri, token).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri} {token:?}");
            assert_eq!(body, unknown_body, "{uri} {token:?}");
        }
        // Other methods: the same 404, never 405, even with the right token.
        for method in ["POST", "PUT", "DELETE"] {
            let (status, _, body) = send(&app, method, uri, Some(TEST_TOKEN)).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{method} {uri}");
            assert_eq!(body, unknown_body);
        }
    }
    cleanup(root, releases);
}

#[tokio::test]
async fn m67_update_endpoints_404_when_feature_is_off() {
    let (app, root, releases) = release_app(false);
    for uri in ["/api/update/manifest", "/api/update/download/linux"] {
        let (status, _, _) = send(&app, "GET", uri, Some(TEST_TOKEN)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
    cleanup(root, releases);
}

#[tokio::test]
async fn m76_signature_endpoint_serves_only_a_wellformed_signature() {
    let (app, root, releases) = release_app(true);
    // No manifest.json.sig yet: the plain 404, so old releases stay unsigned.
    let (status, _, _) = send(&app, "GET", "/api/update/signature", Some(TEST_TOKEN)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // A malformed one is not served.
    std::fs::write(releases.join("manifest.json.sig"), "not a signature").unwrap();
    let (status, _, _) = send(&app, "GET", "/api/update/signature", Some(TEST_TOKEN)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let sig = "ab".repeat(64);
    std::fs::write(releases.join("manifest.json.sig"), format!("{sig}\n")).unwrap();
    let (status, headers, body) = send(&app, "GET", "/api/update/signature", Some(TEST_TOKEN)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(body, sig.as_bytes());
    // The token still gates it.
    let (status, _, _) = send(&app, "GET", "/api/update/signature", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    cleanup(root, releases);
}

#[tokio::test]
async fn m67_valid_token_serves_manifest_and_exact_binaries() {
    let (app, root, releases) = release_app(true);
    let (status, headers, body) = send(&app, "GET", "/api/update/manifest", Some(TEST_TOKEN)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "application/json");
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    let manifest: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(manifest["version"], "0.66.0");
    assert_eq!(manifest["commit"], "abc1234");

    for (platform, expected) in [("linux", LINUX_BYTES), ("windows", WINDOWS_BYTES)] {
        let uri = format!("/api/update/download/{platform}");
        let (status, headers, body) = send(&app, "GET", &uri, Some(TEST_TOKEN)).await;
        assert_eq!(status, StatusCode::OK, "{platform}");
        assert_eq!(body, expected, "{platform}");
        assert_eq!(headers[header::CONTENT_TYPE], "application/octet-stream");
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert_eq!(
            headers[header::CONTENT_LENGTH],
            expected.len().to_string().as_str()
        );
    }
    cleanup(root, releases);
}

#[tokio::test]
async fn m67_download_streams_a_multi_chunk_file_exactly() {
    let (app, root, releases) = release_app(true);
    let big: Vec<u8> = (0..(300 * 1024 + 7)).map(|i| (i * 31 % 251) as u8).collect();
    std::fs::write(releases.join("poz2-client-linux"), &big).unwrap();
    let (status, headers, body) =
        send(&app, "GET", "/api/update/download/linux", Some(TEST_TOKEN)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_LENGTH], big.len().to_string().as_str());
    assert!(body == big, "streamed bytes differ");
    cleanup(root, releases);
}

#[tokio::test]
async fn m67_unknown_platforms_and_traversal_are_404() {
    let (app, root, releases) = release_app(true);
    for uri in [
        "/api/update/download/macos",
        "/api/update/download/Windows",
        "/api/update/download/..%2Fetc%2Fpasswd",
        "/api/update/download/..%2Fmanifest.json",
        "/api/update/download/%FF",
        "/api/update/download/",
        "/api/update/download/linux/extra",
        "/api/update/download/../manifest",
    ] {
        let (status, _, _) = send(&app, "GET", uri, Some(TEST_TOKEN)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
    cleanup(root, releases);
}

#[tokio::test]
async fn m67_manifest_with_unsafe_file_name_is_refused() {
    let (app, root, releases) = release_app(true);
    std::fs::write(releases.join("secret.txt"), b"do not serve").unwrap();
    for name in ["../secret.txt", "/etc/passwd", "sub/dir", ".hidden", ""] {
        let manifest = serde_json::json!({
            "version": "0.66.0", "commit": "abc1234",
            "platforms": { "linux": { "file": name } }
        });
        std::fs::write(releases.join("manifest.json"), manifest.to_string()).unwrap();
        let (status, _, _) =
            send(&app, "GET", "/api/update/download/linux", Some(TEST_TOKEN)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{name:?}");
    }
    cleanup(root, releases);
}

#[tokio::test]
async fn m67_public_page_never_mentions_the_update_api() {
    let (app, root, releases) = release_app(true);
    for uri in ["/", "/bugs", "/app.js", "/app.css"] {
        let (status, _, body) = send(&app, "GET", uri, None).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        let text = String::from_utf8(body).unwrap();
        assert!(!text.contains("/api/update"), "{uri} mentions /api/update");
        assert!(!text.contains("update-token"), "{uri} mentions the token header");
    }
    cleanup(root, releases);
}

// ---- Milestone 86: signed releases, damaged release folders, slow and odd clients ----

/// What the updater does: take the manifest and signature off the wire, verify one with the
/// other, then check each download against the manifest.
#[tokio::test]
async fn m86_a_signed_release_verifies_over_the_served_bytes() {
    use poz2_version::release::{SecretKey, hex, sha256, verify_bytes};
    let (app, root, releases) = release_app(true);
    // Odd spacing and a line ending: the signature covers bytes, not parsed JSON.
    let manifest = format!(
        "{{ \"version\":\"0.86.0\",\n\t\"commit\" : \"abc1234\", \"platforms\": {{\n  \"linux\": \
         {{\"file\": \"poz2-client-linux\", \"size\": {}, \"sha256\": \"{}\"}} }} }}\r\n",
        LINUX_BYTES.len(),
        hex(&sha256(LINUX_BYTES)),
    );
    let key = SecretKey::generate().unwrap();
    let sig = key.sign_bytes(manifest.as_bytes());
    std::fs::write(releases.join("manifest.json"), &manifest).unwrap();
    std::fs::write(releases.join("manifest.json.sig"), format!("{sig}\r\n")).unwrap();

    let get = async |what: &str| {
        let (status, headers, body) =
            send(&app, "GET", &format!("/api/update/{what}"), Some(TEST_TOKEN)).await;
        assert_eq!(status, StatusCode::OK, "{what}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        body
    };
    let served = get("manifest").await;
    assert_eq!(served, manifest.as_bytes());
    let served_sig = String::from_utf8(get("signature").await).unwrap();
    verify_bytes(&key.public_key(), &served, &served_sig).expect("the signature holds");

    let parsed: Value = serde_json::from_slice(&served).unwrap();
    let file = get("download/linux").await;
    assert_eq!(parsed["platforms"]["linux"]["sha256"], hex(&sha256(&file)));

    // A manifest changed after signing is still served, and the client can tell.
    std::fs::write(releases.join("manifest.json"), manifest.replace("0.86.0", "0.99.0")).unwrap();
    assert!(verify_bytes(&key.public_key(), &get("manifest").await, &served_sig).is_err());
    cleanup(root, releases);
}

#[tokio::test]
async fn m86_a_damaged_release_folder_answers_the_plain_404() {
    let (app, root, releases) = release_app(true);
    let miss = async |uri: &str, why: &str| {
        let (status, _, body) = send(&app, "GET", uri, Some(TEST_TOKEN)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}: {why}");
        let (_, _, unknown) = send(&app, "GET", "/api/nothing-here", None).await;
        assert_eq!(body, unknown, "{uri}: {why}");
    };
    let sig = releases.join("manifest.json.sig");
    let valid = "ab".repeat(64);
    for (bytes, why) in [
        (vec![0xff; 128], "not text"),
        (Vec::new(), "empty"),
        (valid.as_bytes()[1..].to_vec(), "short"),
        ([valid.as_bytes(), &b" ".repeat(4096)].concat(), "oversized"),
    ] {
        std::fs::write(&sig, bytes).unwrap();
        miss("/api/update/signature", why).await;
    }
    std::fs::remove_file(&sig).unwrap();
    std::fs::create_dir(&sig).unwrap();
    miss("/api/update/signature", "a folder").await;

    std::fs::remove_file(releases.join("poz2-client-linux")).unwrap();
    miss("/api/update/download/linux", "the build is gone").await;

    let manifest = releases.join("manifest.json");
    let padded = format!("{{\"version\":\"{}\"}}", "9".repeat(65 * 1024));
    for (bytes, why) in [
        (padded.into_bytes(), "oversized"),
        (b"{\"version\":\"0.8".to_vec(), "cut short"),
        (b"[]".to_vec(), "not an object"),
        (vec![0xff; 64], "not text"),
    ] {
        std::fs::write(&manifest, bytes).unwrap();
        miss("/api/update/manifest", why).await;
        miss("/api/update/download/windows", why).await;
    }
    std::fs::remove_file(&manifest).unwrap();
    miss("/api/update/manifest", "no release yet").await;
    cleanup(root, releases);
}

#[cfg(unix)]
#[tokio::test]
async fn m86_symlinks_never_lead_out_of_the_served_folders() {
    use std::os::unix::fs::symlink;
    let (app, root, releases) = release_app(true);
    let mut parts = base_fields();
    parts.push(Part::File("files", "shot.png", "image/png", PNG_1X1));
    assert_eq!(post(&app, "203.0.113.40", &parts).await.0, StatusCode::OK);
    let outside = temp_root();
    std::fs::write(&outside, "{\"top\":\"secret\"}").unwrap();

    let shot = root.join("RPT-0001/attachments/1-shot.png");
    for (path, uri) in [
        (shot, "/attachments/RPT-0001/1-shot.png"),
        (releases.join("poz2-client-linux"), "/api/update/download/linux"),
        (releases.join("manifest.json"), "/api/update/manifest"),
    ] {
        std::fs::remove_file(&path).unwrap();
        symlink(&outside, &path).unwrap();
        let (status, _, body) = send(&app, "GET", uri, Some(TEST_TOKEN)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
        assert!(!String::from_utf8_lossy(&body).contains("secret"), "{uri}");
    }
    std::fs::remove_file(outside).unwrap();
    cleanup(root, releases);
}

#[tokio::test]
async fn m86_an_attachment_whose_file_is_gone_is_404() {
    let root = temp_root();
    let app = app(&root, Limits::default());
    let mut parts = base_fields();
    parts.push(Part::File("files", "shot.png", "image/png", PNG_1X1));
    assert_eq!(post(&app, "203.0.113.41", &parts).await.0, StatusCode::OK);
    std::fs::remove_file(root.join("RPT-0001/attachments/1-shot.png")).unwrap();
    let (status, _, _) = get(&app, "/attachments/RPT-0001/1-shot.png").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn m86_a_report_that_never_finishes_arriving_is_408() {
    /// Sends the start of a form, then nothing.
    struct Stalled(Option<Vec<u8>>);
    impl http_body::Body for Stalled {
        type Data = axum::body::Bytes;
        type Error = std::convert::Infallible;
        fn poll_frame(
            mut self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Option<Result<http_body::Frame<Self::Data>, Self::Error>>> {
            match self.0.take() {
                Some(b) => std::task::Poll::Ready(Some(Ok(http_body::Frame::data(b.into())))),
                None => std::task::Poll::Pending,
            }
        }
    }
    let root = temp_root();
    let app = router(
        Store::open(&root).unwrap(),
        AppConfig {
            body_timeout: Duration::from_millis(50),
            ..AppConfig::default()
        },
    );
    let mut start = multipart(&base_fields());
    start.truncate(start.len() / 2);
    let req = Request::post("/api/reports")
        .header(header::CONTENT_TYPE, format!("multipart/form-data; boundary={BOUNDARY}"))
        .body(Body::new(Stalled(Some(start))))
        .unwrap();
    let res = tokio::time::timeout(Duration::from_secs(10), app.clone().oneshot(req))
        .await
        .expect("the server gives up on its own")
        .unwrap();
    assert_eq!(res.status(), StatusCode::REQUEST_TIMEOUT);
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0, "nothing stored");
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn m86_malformed_forms_are_400_and_names_are_not_echoed_at_length() {
    let root = temp_root();
    let app = app(&root, Limits::default());
    let long = "n".repeat(5000);
    let (status, body) = post(&app, "203.0.113.42", &[Part::Text(&long, "x")]).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().unwrap().len() < 100, "{body}");

    let whole = multipart(&base_fields());
    for (ctype, bytes) in [
        ("application/json", b"{}".to_vec()),
        ("multipart/form-data", whole.clone()),
        ("multipart/form-data; boundary=other", whole.clone()),
        (&format!("multipart/form-data; boundary={BOUNDARY}")[..], whole[..whole.len() / 2].to_vec()),
    ] {
        let req = Request::post("/api/reports")
            .header(header::CONTENT_TYPE, ctype)
            .body(Body::from(bytes))
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{ctype}");
    }
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0, "nothing stored");
    std::fs::remove_dir_all(root).unwrap();
}

// ---- Homepage, and the bug form's move to /bugs ----

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob: data:; \
connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";

/// A page: 200, HTML, the strict policy and nothing that policy would block.
async fn page(app: &Router, uri: &str) -> String {
    let (status, h, bytes) = get(app, uri).await;
    assert_eq!(status, StatusCode::OK, "{uri}");
    assert_eq!(h[header::CONTENT_TYPE], "text/html; charset=utf-8", "{uri}");
    assert_eq!(h[header::CONTENT_SECURITY_POLICY], CSP, "{uri}");
    let html = String::from_utf8(bytes).unwrap();
    for blocked in ["<script>", "<style", "style=", "onclick", "src=\"http", "<!--nav-->", "<!--footer-->", "<!--version-->", "<!--gallery-->"] {
        assert!(!html.contains(blocked), "{uri} has {blocked}");
    }
    html
}

#[tokio::test]
async fn the_homepage_presents_the_project() {
    let (app, root, releases) = release_app(true);
    let html = page(&app, "/").await;
    for part in [
        "<h1 id=\"hero-title\">Platoon of Zeroes 2</h1>",
        "Requires your own Steam copy of Company of Heroes 2.",
        "href=\"https://github.com/platoon-of-zeroes-2/poz2\"",
        "href=\"https://github.com/platoon-of-zeroes-2/poz2/releases/latest\"",
        "href=\"mailto:contact@poz2.org\"",
        "href=\"/bugs\"",
        "href=\"/ladder\"",
        "Latest: v0.66.0",
        "GPL-3.0-or-later",
        "not affiliated with or endorsed by Relic Entertainment or SEGA",
    ] {
        assert!(html.contains(part), "{part}");
    }
    assert!(!html.contains("abc1234") && !html.contains("poz2-client-linux"), "only the version leaves the manifest");
    // A query that is not the game's link is still the homepage.
    assert_eq!(page(&app, "/?ref=news").await, html);
    cleanup(root, releases);
}

#[tokio::test]
async fn the_homepage_does_without_a_usable_manifest() {
    let (off, off_root, off_releases) = release_app(false);
    assert!(!page(&off, "/").await.contains("Latest: v"), "releases are off");
    cleanup(off_root, off_releases);

    let (app, root, releases) = release_app(true);
    let manifest = releases.join("manifest.json");
    let long = format!(r#"{{"version":"{}"}}"#, "9".repeat(65));
    for bad in ["{ half", "[]", "{}", r#"{"version":7}"#, r#"{"version":" "}"#, r#"{"version":"1\n2"}"#, &long] {
        std::fs::write(&manifest, bad).unwrap();
        assert!(!page(&app, "/").await.contains("Latest: v"), "{bad}");
    }
    // A publish shows at once, and `v` is not doubled.
    std::fs::write(&manifest, r#"{"version":"v0.92.1"}"#).unwrap();
    assert!(page(&app, "/").await.contains("Latest: v0.92.1<"));
    std::fs::remove_file(&manifest).unwrap();
    assert!(!page(&app, "/").await.contains("Latest: v"));
    cleanup(root, releases);
}

#[tokio::test]
async fn the_manifest_version_is_escaped() {
    let (app, root, releases) = release_app(true);
    let evil = serde_json::json!({ "version": "1\"'><script src=/x>&</script><!--nav-->" });
    std::fs::write(releases.join("manifest.json"), evil.to_string()).unwrap();
    let html = page(&app, "/").await;
    assert!(!html.contains("<script"), "the homepage has no script at all");
    assert!(html.contains("Latest: v1&quot;&#39;&gt;&lt;script src=/x&gt;&amp;&lt;/script&gt;&lt;!--nav--&gt;</span>"));
    cleanup(root, releases);
}

#[tokio::test]
async fn the_games_report_links_still_reach_the_form() {
    let root = temp_root();
    let app = app(&root, Limits::default());
    for query in [
        "map=langres&army=soviet",
        "build=0.92.1-abc1234",
        "build=0.92.1-abc1234&map=Road+to+Kharkov&army=OKW",
        "build=0.92.1-abc1234&map=%C5%81%C3%B3d%C5%BA%0D%0AX:1",
        "report=1",
    ] {
        let (status, h, _) = get(&app, &format!("/?{query}")).await;
        assert_eq!(status, StatusCode::SEE_OTHER, "{query}");
        assert_eq!(h[header::LOCATION], format!("/bugs?{query}"));
        assert!(page(&app, h[header::LOCATION].to_str().unwrap()).await.contains("id=\"report-form\""), "{query}");
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn every_page_has_the_same_navigation() {
    let root = temp_root();
    let app = site(Store::open(&root).unwrap(), AppConfig::default(), None, Some(Ladder::new(&root)));
    for (uri, own) in [
        ("/", "<a href=\"/\" aria-current=\"page\">Home</a>"),
        ("/ladder", "<a href=\"/ladder\" aria-current=\"page\">Ladder</a>"),
        ("/bugs", "<a href=\"/bugs\" aria-current=\"page\">Report a Bug</a>"),
    ] {
        let html = page(&app, uri).await;
        assert!(html.contains(own), "{uri}");
        assert_eq!(html.matches("aria-current").count(), 1, "{uri}");
        assert_eq!(html.matches("<h1").count(), 1, "{uri}");
        assert!(html.contains("<a class=\"brand\" href=\"/\">"), "{uri}");
        for link in ["/", "/ladder", "/bugs"] {
            assert!(html.contains(&format!("<a href=\"{link}\"")), "{uri} has no link to {link}");
        }
        let github = "<a href=\"https://github.com/platoon-of-zeroes-2/poz2\" rel=\"noopener noreferrer\">GitHub</a>";
        assert!(html.contains(github), "{uri}");
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn media_gallery_renders_valid_images_and_rejects_traversal() {
    let root = temp_root();
    let media = temp_root();
    std::fs::create_dir_all(&media).unwrap();
    std::fs::write(media.join("tank.jpg"), b"\xff\xd8\xff\xd9").unwrap();
    std::fs::write(
        media.join("gallery.json"),
        serde_json::json!([
            { "file": "tank.jpg", "title": "Tank <Duel>", "caption": "Redball Express" },
            { "file": "../secret.jpg", "title": "Bad", "caption": "Ignored" },
            { "file": "missing.png", "title": "Missing", "caption": "Ignored" }
        ])
        .to_string(),
    )
    .unwrap();
    let app = poz2_web::http::site_with_media(
        Store::open(&root).unwrap(),
        AppConfig::default(),
        None,
        None,
        Some(media.clone()),
    );
    let html = page(&app, "/").await;
    assert!(html.contains("id=\"gallery-title\""));
    assert!(html.contains("src=\"/media/tank.jpg\""));
    assert!(html.contains("Tank &lt;Duel&gt;"));
    assert!(!html.contains("secret.jpg"));
    assert!(!html.contains("missing.png"));

    let (status, h, bytes) = get(&app, "/media/tank.jpg").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(h[header::CONTENT_TYPE], "image/jpeg");
    assert_eq!(bytes, b"\xff\xd8\xff\xd9");

    for bad in ["/media/..%2Fsecret.jpg", "/media/gallery.json", "/media/missing.png"] {
        let (status, _, _) = get(&app, bad).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{bad}");
    }
    std::fs::remove_dir_all(root).unwrap();
    std::fs::remove_dir_all(media).unwrap();
}
