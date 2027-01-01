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

    // What triage reads on the host, with no reporter address anywhere.
    let list = Store::open(&root).unwrap().list(None).unwrap();
    assert_eq!(list.len(), 1);
    let r = &list[0];
    assert_eq!((r.id.as_str(), r.status), ("RPT-0001", Status::New));
    assert_eq!((r.reporter.as_str(), r.map.as_str()), ("Sgt. Tester", "Langres"));
    assert_eq!(r.title, "Sniper shoots through the church wall");
    assert_eq!(r.attachments[0].filename, "1-my_shot__1_.png");
    assert_eq!((r.attachments[0].is_image, r.attachments[1].is_image), (true, false));
    let raw = std::fs::read_to_string(dir.join("report.json")).unwrap();
    assert!(!raw.contains("203.0.113.10"), "the reporter's address was kept");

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

/// #158: anybody can send a report, nobody has looked at it yet, and its files may hold private
/// things. Over HTTP it only goes in.
#[tokio::test]
async fn reports_and_their_files_are_never_public() {
    let root = temp_root();
    let app = app(&root, Limits::default());
    let mut parts = base_fields();
    parts.push(Part::File("files", "shot.png", "image/png", PNG_1X1));
    parts.push(Part::File("files", "warnings.log", "text/plain", b"private log line\n"));
    let (status, body) = post(&app, "203.0.113.12", &parts).await;
    assert_eq!((status, &body), (StatusCode::OK, &serde_json::json!({"ok": true, "id": "RPT-0001"})));
    assert!(root.join("RPT-0001/attachments/1-shot.png").is_file(), "there is something to hide");
    std::fs::write(root.join("secret.txt"), "private file").unwrap();

    let (_, _, unknown) = get(&app, "/api/nothing-here").await;
    for uri in [
        "/api/reports",
        "/api/reports?status=new",
        "/api/reports/",
        "/api/reports/RPT-0001",
        "/api/reports/RPT-9999",
        "/api/reports/..%2Fsecret.txt",
        "/attachments/RPT-0001/1-shot.png",
        "/attachments/RPT-0001/2-warnings.log",
        "/attachments/RPT-0001/report.json",
        "/attachments/RPT-0001/..%2Freport.json",
        "/attachments/RPT-0001/..%2F..%2Fsecret.txt",
        "/attachments/RPT-0001/%2E%2E",
        "/media/1-shot.png",
        "/fonts/..%2F..%2FRPT-0001%2Freport.json",
        "/github_issues_cache.json",
    ] {
        let (status, _, bytes) = get(&app, uri).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
        assert_eq!(bytes, unknown, "{uri} tells itself from an unknown path");
    }
    for method in ["HEAD", "PUT", "PATCH", "DELETE"] {
        let (status, _, _) = send(&app, method, "/api/reports", None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method}");
    }
    // The public issue list has nothing to do with them.
    let (_, _, issues) = get(&app, "/api/issues").await;
    assert!(!String::from_utf8_lossy(&issues).contains("Sniper"));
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
    let outside = temp_root();
    std::fs::write(&outside, "{\"top\":\"secret\"}").unwrap();

    for (path, uri) in [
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
font-src 'self'; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";

/// A page: 200, HTML, the strict policy and nothing that policy would block.
async fn page(app: &Router, uri: &str) -> String {
    let (status, h, bytes) = get(app, uri).await;
    assert_eq!(status, StatusCode::OK, "{uri}");
    assert_eq!(h[header::CONTENT_TYPE], "text/html; charset=utf-8", "{uri}");
    assert_eq!(h[header::CONTENT_SECURITY_POLICY], CSP, "{uri}");
    let html = String::from_utf8(bytes).unwrap();
    for blocked in ["<script>", "<style", "style=", "onclick", "src=\"http", "<!--nav-->", "<!--footer-->", "<!--version-->", "<!--downloads-->", "<!--checksums-->", "<!--gallery-->", "<!--hero-image-->"] {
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
        "href=\"https://github.com/platoon-of-zeroes/poz2\"",
        "href=\"https://github.com/platoon-of-zeroes/poz2/releases/latest\"",
        "href=\"/download/windows\"",
        "href=\"/download/linux\"",
        "href=\"https://fluxer.gg/FIZtK81A\"",
        "href=\"https://discord.gg/UrXw6WAsKr\"",
        "Windows code signing &amp; SmartScreen",
        "SignPath Foundation",
        "href=\"mailto:contact@poz2.org\"",
        "href=\"/bugs\"",
        "href=\"/ladder\"",
        "Latest: v0.66.0",
        "GPL-3.0-or-later",
        "not affiliated with or endorsed by Relic Entertainment or SEGA",
    ] {
        assert!(html.contains(part), "{part}");
    }
    assert!(!html.contains("abc1234") && !html.contains("poz2-client-linux"), "manifest internals stay out of the page");
    // A query that is not the game's link is still the homepage.
    assert_eq!(page(&app, "/?ref=news").await, html);
    cleanup(root, releases);
}

#[tokio::test]
async fn public_downloads_serve_windows_and_linux_without_token() {
    let (off, off_root, off_releases) = release_app(false);
    assert_eq!(get(&off, "/download/windows").await.0, StatusCode::NOT_FOUND);
    assert_eq!(get(&off, "/download/linux").await.0, StatusCode::NOT_FOUND);
    let off_html = page(&off, "/").await;
    assert!(!off_html.contains("href=\"/download/windows\""), "no broken direct link when releases are off");
    cleanup(off_root, off_releases);

    let (app, root, releases) = release_app(true);
    let (st, h, body) = get(&app, "/download/windows").await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body, WINDOWS_BYTES);
    assert_eq!(
        h[header::CONTENT_DISPOSITION],
        "attachment; filename=\"poz2-client-v0.66.0-windows.exe\""
    );
    assert_eq!(h[header::X_CONTENT_TYPE_OPTIONS], "nosniff");

    let (st, h, body) = get(&app, "/download/linux").await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body, LINUX_BYTES);
    assert_eq!(
        h[header::CONTENT_DISPOSITION],
        "attachment; filename=\"poz2-client-v0.66.0-linux\""
    );

    for bad in ["/download/macos", "/download/Windows", "/download/..%2Fmanifest.json", "/download/"] {
        assert_eq!(get(&app, bad).await.0, StatusCode::NOT_FOUND, "{bad}");
    }
    cleanup(root, releases);
}

/// PT-10: a client from `/download/*` has no token, and updates from the site all the same.
#[tokio::test]
async fn pt10_the_public_manifest_and_signature_verify_without_a_token() {
    use poz2_version::release::{SecretKey, verify_bytes};
    let (app, root, releases) = release_app(true);
    // Odd spacing and a line ending: the signature covers bytes, not parsed JSON.
    let manifest = "{ \"version\":\"0.94.0\",\n\t\"commit\" : \"abc1234\", \"platforms\": {} }\r\n";
    let key = SecretKey::generate().unwrap();
    let sig = key.sign_bytes(manifest.as_bytes());
    std::fs::write(releases.join("manifest.json"), manifest).unwrap();
    std::fs::write(releases.join("manifest.json.sig"), format!("{sig}\n")).unwrap();

    let mut served = Vec::new();
    for (uri, content_type) in [
        ("/download/manifest.json", "application/json"),
        ("/download/manifest.json.sig", "text/plain; charset=utf-8"),
    ] {
        let (status, headers, body) = send(&app, "GET", uri, None).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert_eq!(headers[header::CONTENT_TYPE], content_type, "{uri}");
        assert_eq!(headers[header::CACHE_CONTROL], "public, max-age=60", "{uri}");
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff", "{uri}");
        let (status, headers, empty) = send(&app, "HEAD", uri, None).await;
        assert_eq!((status, empty.len()), (StatusCode::OK, 0), "HEAD {uri}");
        assert_eq!(headers[header::CONTENT_LENGTH], body.len().to_string().as_str(), "HEAD {uri}");
        assert_eq!(send(&app, "POST", uri, None).await.0, StatusCode::METHOD_NOT_ALLOWED, "{uri}");
        served.push(body);
    }
    assert_eq!(served[0], manifest.as_bytes());
    let served_sig = String::from_utf8(served.remove(1)).unwrap();
    verify_bytes(&key.public_key(), &served[0], &served_sig).expect("the signature holds");

    // The token-gated pair serves the same bytes, and only with the token.
    for (uri, body) in [("/api/update/manifest", served[0].as_slice()), ("/api/update/signature", served_sig.as_bytes())] {
        assert_eq!(send(&app, "GET", uri, Some(TEST_TOKEN)).await.2, body, "{uri}");
        assert_eq!(send(&app, "GET", uri, None).await.0, StatusCode::NOT_FOUND, "{uri}");
    }
    cleanup(root, releases);
}

#[tokio::test]
async fn pt10_a_missing_public_manifest_or_signature_is_the_plain_404() {
    const BOTH: [&str; 2] = ["/download/manifest.json", "/download/manifest.json.sig"];
    async fn miss(app: &Router, uri: &str, why: &str) {
        let (status, headers, body) = send(app, "GET", uri, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}: {why}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store", "{uri}: {why}: a miss is not cached");
        assert_eq!(body, send(app, "GET", "/api/nothing-here", None).await.2, "{uri}: {why}");
    }
    let (off, off_root, off_releases) = release_app(false);
    std::fs::write(off_releases.join("manifest.json.sig"), "ab".repeat(64)).unwrap();
    for uri in BOTH {
        miss(&off, uri, "releases are off").await;
    }
    cleanup(off_root, off_releases);

    let (app, root, releases) = release_app(true);
    // An unsigned release: the manifest is there, its signature is not.
    assert_eq!(get(&app, BOTH[0]).await.0, StatusCode::OK);
    miss(&app, BOTH[1], "unsigned").await;
    std::fs::write(releases.join("manifest.json.sig"), "not a signature").unwrap();
    miss(&app, BOTH[1], "malformed").await;
    std::fs::write(releases.join("manifest.json"), "{ half").unwrap();
    miss(&app, BOTH[0], "malformed").await;
    std::fs::remove_file(releases.join("manifest.json")).unwrap();
    miss(&app, BOTH[0], "no release yet").await;
    // Nothing else in the folder is reachable by name.
    std::fs::write(releases.join("other.json"), "{}").unwrap();
    for uri in ["/download/other.json", "/download/poz2-client-linux", "/download/manifest.json/", "/download/Manifest.json"] {
        miss(&app, uri, "not a public name").await;
    }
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
        ("/encyclopedia", "<a href=\"/encyclopedia\" aria-current=\"page\">Encyclopedia</a>"),
        ("/link", "<a href=\"/link\" aria-current=\"page\">Link Steam</a>"),
        ("/bugs", "<a href=\"/bugs\" aria-current=\"page\">Report a Bug</a>"),
    ] {
        let html = page(&app, uri).await;
        assert!(html.contains(own), "{uri}");
        assert_eq!(html.matches("aria-current").count(), 1, "{uri}");
        assert_eq!(html.matches("<h1").count(), 1, "{uri}");
        assert!(html.contains("<a class=\"brand\" href=\"/\">"), "{uri}");
        for link in ["/", "/ladder", "/encyclopedia", "/link", "/bugs"] {
            assert!(html.contains(&format!("<a href=\"{link}\"")), "{uri} has no link to {link}");
        }
        let github = "<a href=\"https://github.com/platoon-of-zeroes/poz2\" rel=\"noopener noreferrer\">GitHub</a>";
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
    assert!(html.contains("<section class=\"hero\"") && !html.contains("hero-image"), "no picture, no broken link to it");
    std::fs::write(media.join("main-menu.jpg"), b"\xff\xd8\xff\xd9").unwrap();
    assert!(page(&app, "/").await.contains("<img class=\"hero-image\" src=\"/media/main-menu.jpg\" alt=\"\""));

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

// ---- v0.97: typefaces ----

#[tokio::test]
async fn typefaces_come_from_this_site_only() {
    let root = temp_root();
    let app = site(Store::open(&root).unwrap(), AppConfig::default(), None, Some(Ladder::new(&root)));
    let (_, _, css) = get(&app, "/app.css").await;
    let css = String::from_utf8(css).unwrap();
    assert!(!css.contains("//") && !css.contains("@import"), "the style sheet asks another site");
    let named: Vec<&str> = css.split("url(\"").skip(1).map(|rest| rest.split('"').next().unwrap()).collect();
    assert_eq!(named.len(), 4, "{named:?}");
    for uri in named {
        let (status, h, bytes) = get(&app, uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert_eq!(h[header::CONTENT_TYPE], "font/woff2", "{uri}");
        assert_eq!(h[header::CACHE_CONTROL], "public, max-age=31536000, immutable", "{uri}");
        assert_eq!(h[header::X_CONTENT_TYPE_OPTIONS], "nosniff", "{uri}");
        assert!(bytes.starts_with(b"wOF2"), "{uri}");
    }
    let (status, _, license) = get(&app, "/fonts/OFL-Barlow.txt").await;
    assert_eq!(status, StatusCode::OK);
    assert!(String::from_utf8(license).unwrap().contains("SIL OPEN FONT LICENSE"));
    for uri in ["/fonts/", "/fonts/Nope.woff2", "/fonts/barlow-regular.woff2", "/fonts/..%2Fapp.css"] {
        assert_eq!(get(&app, uri).await.0, StatusCode::NOT_FOUND, "{uri}");
    }
    for uri in ["/", "/ladder", "/link", "/bugs"] {
        let html = page(&app, uri).await;
        let preloads: Vec<&str> = html.split("rel=\"preload\" href=\"").skip(1).map(|rest| rest.split('"').next().unwrap()).collect();
        assert_eq!(preloads.len(), 2, "{uri}");
        assert!(preloads.iter().all(|font| css.contains(font)), "{uri} preloads what the style sheet does not use");
    }
    std::fs::remove_dir_all(root).unwrap();
}

// ---- #158: known issues from GitHub ----

mod issues {
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    use poz2_web::LinkConfig;
    use poz2_web::github::{Answer, CACHE_FILE, IssueBoard, IssueSource};
    use poz2_web::http::site_with_issues;

    use super::*;

    /// GitHub without the internet: its pages, or nothing while it is down.
    #[derive(Default)]
    struct Fake {
        pages: Mutex<Option<Vec<Vec<Value>>>>,
        etag: Mutex<String>,
        /// Page and `If-None-Match` of every request.
        asked: Mutex<Vec<(u32, Option<String>)>>,
    }

    impl Fake {
        fn has(&self, etag: &str, pages: Vec<Vec<Value>>) {
            *self.etag.lock().unwrap() = etag.into();
            *self.pages.lock().unwrap() = Some(pages);
        }

        fn goes_down(&self) {
            *self.pages.lock().unwrap() = None;
        }

        fn asked(&self) -> Vec<(u32, Option<String>)> {
            std::mem::take(&mut *self.asked.lock().unwrap())
        }
    }

    impl IssueSource for Fake {
        fn page(&self, page: u32, etag: Option<&str>) -> Result<Answer, String> {
            self.asked.lock().unwrap().push((page, etag.map(str::to_string)));
            let pages = self.pages.lock().unwrap();
            let pages = pages.as_ref().ok_or("timed out")?;
            let current = self.etag.lock().unwrap().clone();
            if etag == Some(&current) {
                return Ok(Answer::NotModified);
            }
            let body = pages.get(page as usize - 1).cloned().unwrap_or_default();
            Ok(Answer::Page { etag: Some(current), body: serde_json::to_vec(&body).unwrap() })
        }
    }

    /// An issue in GitHub's shape, with fields the site has no use for.
    fn issue(number: u64, title: &str, state: &str, reason: Option<&str>) -> Value {
        serde_json::json!({
            "number": number, "title": title, "state": state, "state_reason": reason,
            "html_url": "https://evil.example/", "user": { "login": "somebody" },
            "labels": [{ "name": "bug", "color": "D73A4A", "url": "https://evil.example/" }],
            "body": "## What happened?\nTanks **stop**.", "comments": 2,
            "created_at": "2026-12-01T00:00:00Z", "updated_at": "2026-12-29T03:25:55Z"
        })
    }

    fn app(root: &Path, board: &Arc<IssueBoard>) -> Router {
        let store = Store::open(root).unwrap();
        site_with_issues(store, AppConfig::default(), None, None, None, LinkConfig::default(), board.clone())
    }

    async fn listed(app: &Router) -> Value {
        let (status, h, bytes) = get(app, "/api/issues").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(h[header::CONTENT_TYPE], "application/json");
        assert_eq!(h[header::CACHE_CONTROL], "public, max-age=60");
        serde_json::from_slice(&bytes).unwrap()
    }

    fn numbers(answer: &Value) -> Vec<u64> {
        answer["issues"].as_array().unwrap().iter().map(|i| i["number"].as_u64().unwrap()).collect()
    }

    #[tokio::test]
    async fn a_new_site_answers_before_github_does() {
        let root = temp_root();
        let app = super::app(&root, Limits::default());
        let nothing = serde_json::json!({ "issues": [], "updated_at": null, "stale": true });
        assert_eq!(listed(&app).await, nothing);
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0, "a router alone asks nobody and writes nothing");
        assert_eq!(send(&app, "POST", "/api/issues", None).await.0, StatusCode::METHOD_NOT_ALLOWED);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn issues_come_cleaned_and_without_pull_requests() {
        let root = temp_root();
        std::fs::create_dir_all(&root).unwrap();
        let fake = Fake::default();
        let mut pull = issue(7, "A pull request", "open", None);
        pull["pull_request"] = serde_json::json!({ "url": "https://api.github.com/x" });
        let mut odd = issue(5, "<script>alert(1)</script>\u{202e}\nname", "closed", Some("something new"));
        odd["labels"] = serde_json::json!([{ "name": "x", "color": "red;}" }, { "name": "y", "color": null }]);
        odd["body"] = Value::Null;
        fake.has("one", vec![vec![issue(9, "Tanks stop", "closed", Some("not_planned")), pull, odd]]);
        let board = Arc::new(IssueBoard::open(&root));
        board.refresh(&fake).unwrap();

        let answer = listed(&app(&root, &board)).await;
        assert_eq!(answer["stale"], false);
        assert!(answer["updated_at"].as_str().unwrap().ends_with('Z'));
        assert_eq!(
            answer["issues"],
            serde_json::json!([
                {
                    "number": 9, "title": "Tanks stop", "state": "closed", "state_reason": "not_planned",
                    "labels": [{ "name": "bug", "color": "d73a4a" }],
                    "html_url": "https://github.com/platoon-of-zeroes/poz2/issues/9",
                    "updated_at": "2026-12-29T03:25:55Z", "comments": 2, "excerpt": "Tanks stop."
                },
                {
                    "number": 5, "title": "<script>alert(1)</script> name", "state": "closed", "state_reason": null,
                    "labels": [{ "name": "x", "color": null }, { "name": "y", "color": null }],
                    "html_url": "https://github.com/platoon-of-zeroes/poz2/issues/5",
                    "updated_at": "2026-12-29T03:25:55Z", "comments": 2, "excerpt": ""
                }
            ])
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn every_page_is_read_and_an_unchanged_list_costs_one_question() {
        let root = temp_root();
        std::fs::create_dir_all(&root).unwrap();
        let fake = Fake::default();
        let full = (101..=200).rev().map(|n| issue(n, "x", "open", None)).collect();
        // 101 slipped onto the second page while it was being asked for.
        fake.has("one", vec![full, vec![issue(101, "x", "open", None), issue(3, "x", "open", None)]]);
        let board = Arc::new(IssueBoard::open(&root));
        let app = app(&root, &board);
        board.refresh(&fake).unwrap();
        assert_eq!(fake.asked(), [(1, None), (2, None)]);
        let shown = numbers(&listed(&app).await);
        assert_eq!((shown.len(), shown[0], shown[100]), (101, 200, 3));

        board.refresh(&fake).unwrap();
        assert_eq!(fake.asked(), [(1, Some("one".to_string()))]);
        assert_eq!(numbers(&listed(&app).await), shown);

        // An issue GitHub no longer has goes from here as well.
        fake.has("two", vec![vec![issue(3, "x", "closed", Some("completed"))]]);
        board.refresh(&fake).unwrap();
        assert_eq!(numbers(&listed(&app).await), [3]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn an_outage_shows_the_last_list_marked_stale_even_after_a_restart() {
        let root = temp_root();
        std::fs::create_dir_all(&root).unwrap();
        let fake = Fake::default();
        fake.has("one", vec![vec![issue(1, "x", "open", None)]]);
        let board = Arc::new(IssueBoard::open(&root));
        let site = app(&root, &board);
        board.refresh(&fake).unwrap();
        let checked = listed(&site).await["updated_at"].clone();
        fake.goes_down();
        assert!(board.refresh(&fake).is_err());
        let answer = listed(&site).await;
        assert_eq!((&answer["stale"], &answer["updated_at"], numbers(&answer)), (&true.into(), &checked, vec![1]));

        let board = Arc::new(IssueBoard::open(&root));
        let site = app(&root, &board);
        assert_eq!(listed(&site).await, answer, "straight from the disk");
        assert!(board.refresh(&fake).is_err());
        assert_eq!(listed(&site).await, answer);
        fake.asked();
        fake.has("one", vec![]);
        board.refresh(&fake).unwrap();
        assert_eq!(fake.asked(), [(1, Some("one".to_string()))], "the kept ETag still counts");
        let answer = listed(&site).await;
        assert_eq!((&answer["stale"], numbers(&answer)), (&false.into(), vec![1]));

        // Not a report, so triage never trips over it.
        assert!(root.join(CACHE_FILE).is_file());
        assert!(Store::open(&root).unwrap().list(None).unwrap().is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn half_an_answer_or_a_damaged_file_does_no_harm() {
        let root = temp_root();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join(CACHE_FILE), "{ half a fi").unwrap();
        let board = Arc::new(IssueBoard::open(&root));
        let app = app(&root, &board);
        assert!(numbers(&listed(&app).await).is_empty());
        let fake = Fake::default();
        fake.has("one", vec![vec![issue(1, "x", "open", None)]]);
        board.refresh(&fake).unwrap();

        // The second page makes no sense: keep the old list, and ask for all of it again.
        let full = (101..=200).map(|n| issue(n, "x", "open", None)).collect();
        fake.has("two", vec![full, vec![serde_json::json!({ "message": "odd" })]]);
        assert!(board.refresh(&fake).is_err());
        let answer = listed(&app).await;
        assert_eq!((&answer["stale"], numbers(&answer)), (&true.into(), vec![1]));
        fake.asked();
        assert!(board.refresh(&fake).is_err());
        assert_eq!(fake.asked()[0], (1, Some("one".to_string())));

        // The cache of another build is shown, but not trusted to be complete.
        let kept = std::fs::read_to_string(root.join(CACHE_FILE)).unwrap();
        let mut kept: Value = serde_json::from_str(&kept).unwrap();
        kept["written_by"] = "0.0.1".into();
        std::fs::write(root.join(CACHE_FILE), kept.to_string()).unwrap();
        fake.has("one", vec![vec![issue(2, "x", "open", None)]]);
        let board = IssueBoard::open(&root);
        board.refresh(&fake).unwrap();
        assert_eq!(fake.asked().last().unwrap(), &(1, None));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn the_bug_desk_shows_them_as_text_and_says_reports_are_private() {
        let root = temp_root();
        let app = super::app(&root, Limits::default());
        let html = page(&app, "/bugs").await;
        for part in [
            "Known Issues &amp; Fixes",
            "data-filter=\"all\" aria-pressed=\"true\">All<",
            "data-filter=\"open\" aria-pressed=\"false\">Open<",
            "data-filter=\"closed\" aria-pressed=\"false\">Fixed / Closed<",
            "privately to the maintainers",
        ] {
            assert!(html.contains(part), "{part}");
        }
        assert!(!html.contains("Recent Reports") && !html.contains("Reports are public"));
        let (_, _, script) = get(&app, "/app.js").await;
        let script = String::from_utf8(script).unwrap();
        for way_in in ["innerHTML", "outerHTML", "insertAdjacentHTML", "document.write", "/attachments/"] {
            assert!(!script.contains(way_in), "{way_in}");
        }
        for part in ["fetch(\"/api/issues\"", "link.rel = \"noopener noreferrer\"", "link.target = \"_blank\""] {
            assert!(script.contains(part), "{part}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}

// ---- v0.93: linking a Steam account ----

mod linking {
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    use poz2_web::LinkConfig;
    use poz2_web::http::site_with_links;
    use poz2_web::steam::{Coh2Match, RelicClient, Standings, SteamVerifier, parse_recent_matches, parse_standings};

    use super::*;

    const ANN: &str = "76561198000000001";
    const BO: &str = "76561198000000002";
    const ORIGIN: &str = "https://poz2.example";
    /// Answers in the shape Relic gives them, about nobody.
    const RELIC_STAT: &[u8] = include_bytes!("data/relic_personal_stat.json");
    const RELIC_HISTORY: &[u8] = include_bytes!("data/relic_match_history.json");

    /// Steam and Relic without the internet. Steam confirms every assertion signed `good`.
    #[derive(Default)]
    struct Fake {
        steam_down: Mutex<bool>,
        relic: Mutex<Option<Standings>>,
        relic_down: Mutex<bool>,
        /// Relic's match history answer; it does not come without one.
        history: Mutex<Option<Vec<u8>>>,
        asked: Mutex<Vec<Vec<(String, String)>>>,
    }

    impl SteamVerifier for Fake {
        fn check_authentication(&self, params: &[(String, String)]) -> Result<bool, String> {
            self.asked.lock().unwrap().push(params.to_vec());
            if *self.steam_down.lock().unwrap() {
                return Err("timed out".into());
            }
            Ok(params.contains(&("openid.sig".into(), "good".into())))
        }
    }

    impl RelicClient for Fake {
        fn standings(&self, _: &str) -> Result<Option<Standings>, String> {
            if *self.relic_down.lock().unwrap() { Err("timed out".into()) } else { Ok(self.relic.lock().unwrap().clone()) }
        }

        fn recent_matches(&self, profile_id: u64) -> Result<Vec<Coh2Match>, String> {
            parse_recent_matches(self.history.lock().unwrap().as_deref().ok_or("timed out")?, profile_id)
        }
    }

    struct Site {
        app: Router,
        fake: Arc<Fake>,
        root: PathBuf,
    }

    impl Drop for Site {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn site_with(public_url: Option<&str>, cfg: AppConfig) -> Site {
        let root = temp_root();
        let store = Store::open(root.join("bugs")).unwrap();
        let fake = Arc::new(Fake::default());
        let links = LinkConfig { public_url: public_url.map(str::to_string), steam: fake.clone(), relic: fake.clone() };
        let app = site_with_links(store, cfg, None, Some(Ladder::new(&root)), None, links);
        Site { app, fake, root }
    }

    fn new_site() -> Site {
        site_with(Some(ORIGIN), AppConfig::default())
    }

    fn standings(alias: &str, rank: u8) -> Option<Standings> {
        Some(Standings { alias: Some(alias.into()), country: Some("us".into()), rank: Some(rank), ..Standings::default() })
    }

    fn key(n: u8) -> String {
        format!("{n:02x}").repeat(32)
    }

    struct Answer {
        status: StatusCode,
        headers: axum::http::HeaderMap,
        body: String,
    }

    async fn ask(app: &Router, uri: &str, headers: &[(&str, &str)]) -> Answer {
        let mut req = Request::get(uri);
        for (name, value) in headers {
            req = req.header(*name, *value);
        }
        let res = app.clone().oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
        let (status, headers) = (res.status(), res.headers().clone());
        let body = String::from_utf8(res.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
        Answer { status, headers, body }
    }

    fn encode(text: &str) -> String {
        text.bytes().map(|b| format!("%{b:02X}")).collect()
    }

    fn decode(text: &str) -> String {
        let mut out = Vec::new();
        let mut rest = text.as_bytes();
        while let [first, tail @ ..] = rest {
            if *first == b'%' {
                out.push(u8::from_str_radix(std::str::from_utf8(&tail[..2]).unwrap(), 16).unwrap());
                rest = &tail[2..];
            } else {
                out.push(*first);
                rest = tail;
            }
        }
        String::from_utf8(out).unwrap()
    }

    /// Start a sign-in. The browser's cookie, and the address Steam is to return to.
    async fn start(app: &Router, pubkey: &str, name: &str) -> (String, String) {
        start_with(app, &format!("pubkey={pubkey}&name={}", encode(name))).await
    }

    async fn start_with(app: &Router, query: &str) -> (String, String) {
        let res = ask(app, &format!("/auth/steam?{query}"), &[]).await;
        assert_eq!(res.status, StatusCode::SEE_OTHER, "{}", res.body);
        let to = res.headers[header::LOCATION].to_str().unwrap();
        let query = to.strip_prefix("https://steamcommunity.com/openid/login?").expect("only ever to Steam");
        let field = |name: &str| decode(query.split('&').find_map(|p| p.strip_prefix(&format!("{name}="))).unwrap());
        assert_eq!(field("openid.ns"), "http://specs.openid.net/auth/2.0");
        assert_eq!(field("openid.mode"), "checkid_setup");
        assert_eq!(field("openid.claimed_id"), "http://specs.openid.net/auth/2.0/identifier_select");
        assert_eq!(field("openid.identity"), "http://specs.openid.net/auth/2.0/identifier_select");
        let back = field("openid.return_to");
        assert_eq!(field("openid.realm"), format!("{}/", back.split("/auth/").next().unwrap()));
        let set = res.headers[header::SET_COOKIE].to_str().unwrap();
        assert!(set.contains("; HttpOnly; SameSite=Lax"), "{set}");
        assert_eq!(set.ends_with("; Secure"), back.starts_with("https://"));
        (set.split(';').next().unwrap().to_string(), back)
    }

    /// The path and query Steam sends the browser back with.
    fn returned(back: &str, steam_id: &str, sig: &str) -> String {
        let claimed = format!("https://steamcommunity.com/openid/id/{steam_id}");
        let fields = [
            ("openid.ns", "http://specs.openid.net/auth/2.0"),
            ("openid.mode", "id_res"),
            ("openid.op_endpoint", "https://steamcommunity.com/openid/login"),
            ("openid.claimed_id", &claimed),
            ("openid.identity", &claimed),
            ("openid.return_to", back),
            ("openid.response_nonce", "2026-12-26T00:00:00Zabc"),
            ("openid.assoc_handle", "1234567890"),
            ("openid.signed", "signed,op_endpoint,claimed_id,identity,return_to,response_nonce,assoc_handle"),
            ("openid.sig", sig),
        ];
        let query: String = fields.iter().map(|(k, v)| format!("&{k}={}", encode(v))).collect();
        let path = &back[back.find("/auth/").unwrap()..];
        format!("{path}{query}")
    }

    /// The whole way: start, sign in on Steam, come back.
    async fn link(site: &Site, pubkey: &str, name: &str, steam_id: &str) -> Answer {
        let (cookie, back) = start(&site.app, pubkey, name).await;
        let res = ask(&site.app, &returned(&back, steam_id, "good"), &[("cookie", &cookie)]).await;
        assert_eq!(res.headers[header::CONTENT_SECURITY_POLICY], CSP);
        assert_eq!(res.headers[header::CACHE_CONTROL], "no-store");
        res
    }

    /// The whole way with a link the game on computer `n` made, in the browser of that computer.
    async fn link_from_game(site: &Site, n: u8, name: &str, steam_id: &str) -> Answer {
        let (seed, pubkey) = key_pair(n);
        let ts = now();
        let sig = poz2_version::sign_link_proof(&seed, ts);
        let (cookie, back) = start_with(&site.app, &format!("pubkey={pubkey}&name={}&ts={ts}&sig={sig}", encode(name))).await;
        ask(&site.app, &returned(&back, steam_id, "good"), &[("cookie", &cookie), ("user-agent", "Mozilla/5.0 (X11; Linux x86_64)")]).await
    }

    fn file(root: &Path) -> Value {
        serde_json::from_slice(&std::fs::read(root.join("identities.json")).unwrap()).unwrap()
    }

    async fn json(app: &Router, uri: &str) -> Value {
        let res = ask(app, uri, &[]).await;
        assert_eq!(res.status, StatusCode::OK, "{uri}: {}", res.body);
        assert!(!res.body.contains("7656119"), "{uri} tells the Steam ID: {}", res.body);
        serde_json::from_str(&res.body).unwrap()
    }

    #[tokio::test]
    async fn the_link_page_explains_and_leads_to_steam() {
        let site = new_site();
        let empty = page(&site.app, "/link").await;
        assert!(empty.contains("<form action=\"/link\" method=\"get\">") && !empty.contains("Sign in through Steam"));
        for part in ["never touches POZ2", "Shows you as a verified player", "Name#1234", "starting Elo", "lose your local key file"] {
            assert!(empty.contains(part), "{part}");
        }
        let ready = page(&site.app, &format!("/link?pubkey={}&name=Ann+%22%3Cb%3E", key(0).to_uppercase())).await;
        assert!(ready.contains("66687aadf862bd77"), "the player ID to compare");
        assert!(ready.contains(">#9175</span>"), "and the tag");
        assert!(ready.contains("Ann &quot;&lt;b&gt;") && !ready.contains("<b>"));
        // A plain link: `form-action 'self'` would stop a form on its way to Steam.
        assert!(ready.contains(&format!("href=\"/auth/steam?pubkey={}&amp;name=Ann%20%22%3Cb%3E&amp;use_steam_name=1\">Sign in and use my Steam name</a>", key(0))));
        assert!(ready.contains(&format!("href=\"/auth/steam?pubkey={}&amp;name=Ann%20%22%3Cb%3E\">Sign in as Ann &quot;&lt;b&gt;</a>", key(0))));
        // The name a new player has not changed is no choice.
        let fresh = page(&site.app, &format!("/link?pubkey={}&name=Commander", key(0))).await;
        assert!(fresh.contains(">Sign in through Steam</a>") && !fresh.contains("Sign in as"));
        let bad = ask(&site.app, "/link?pubkey=%3Cscript%3E", &[]).await;
        assert_eq!(bad.status, StatusCode::BAD_REQUEST);
        assert!(!bad.body.contains("<script") && !bad.body.contains("/auth/steam?pubkey"));
    }

    #[tokio::test]
    async fn signing_in_links_the_key() {
        let site = new_site();
        *site.fake.relic.lock().unwrap() = standings("Ann <3", 14);
        let res = link(&site, &key(1), "Ann", ANN).await;
        assert_eq!(res.status, StatusCode::OK, "{}", res.body);
        for part in ["Steam account linked", "Ann &lt;3", "Rank 14 (starting Elo 1540)", "back to the game"] {
            assert!(res.body.contains(part), "{part}: {}", res.body);
        }
        let asked = site.fake.asked.lock().unwrap()[0].clone();
        assert!(asked.contains(&("openid.mode".into(), "check_authentication".into())));
        assert!(asked.iter().all(|(k, _)| k.starts_with("openid.")));

        let file = file(&site.root);
        assert_eq!(file["schema"], "poz2.identities.v1");
        let mut ann = file["players"][key(1)].clone();
        assert!(ann["linked_at_epoch_secs"].as_u64().unwrap() > 1_700_000_000);
        ann["linked_at_epoch_secs"] = 0.into();
        let id = poz2_web::identity::player_id(&key(1)).unwrap();
        assert_eq!(
            ann,
            serde_json::json!({
                "pubkey_hex": key(1), "player_id": id, "display_name": "Ann", "steam_id": ANN, "steam_name": "Ann <3",
                "coh2_imported_rank": 14, "coh2_imported_elo": 1540.0, "country_code": "US",
                "linked_at_epoch_secs": 0, "revoked": false, "link_unproven": true,
            })
        );
        assert!(std::fs::read_dir(&site.root).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().contains("tmp")));

        assert_eq!(
            json(&site.app, &format!("/api/identity/status?pubkey={}", key(1))).await,
            serde_json::json!({
                "linked": true, "verified": true, "revoked": false, "account_key": key(1), "player_id": id, "display_name": "Ann",
                "discriminator": poz2_version::discriminator_from_pubkey(&key(1)),
                "steam_linked": true, "steam_name": "Ann <3", "coh2_imported_rank": 14, "coh2_imported_elo": 1540.0,
            })
        );
        let nobody = json(&site.app, &format!("/api/identity/status?pubkey={}", key(9))).await;
        assert_eq!((&nobody["linked"], &nobody["verified"], &nobody["display_name"]), (&false.into(), &false.into(), &Value::Null));
        for bad in ["", "?pubkey=", "?pubkey=xyz", &format!("?pubkey={}", key(0xab).to_uppercase())] {
            assert_eq!(ask(&site.app, &format!("/api/identity/status{bad}"), &[]).await.status, StatusCode::BAD_REQUEST, "{bad}");
        }
    }

    #[tokio::test]
    async fn a_sign_in_works_once_and_only_in_the_browser_that_started_it() {
        let site = new_site();
        let (cookie, back) = start(&site.app, &key(1), "Ann").await;
        let uri = returned(&back, ANN, "good");
        assert_eq!(ask(&site.app, &uri, &[("cookie", &format!("a=b; {cookie}"))]).await.status, StatusCode::OK);
        let before = file(&site.root);
        let again = ask(&site.app, &uri, &[("cookie", &cookie)]).await;
        assert_eq!(again.status, StatusCode::BAD_REQUEST);
        assert!(again.body.contains("already used"));

        let (_, back) = start(&site.app, &key(2), "Mallory").await;
        let (other_cookie, _) = start(&site.app, &key(3), "Ann").await;
        for headers in [&[][..], &[("cookie", other_cookie.as_str())][..]] {
            let res = ask(&site.app, &returned(&back, ANN, "good"), headers).await;
            assert_eq!(res.status, StatusCode::BAD_REQUEST);
        }
        for uri in ["/auth/steam/callback", "/auth/steam/callback?state=", "/auth/steam/callback?state=nope"] {
            assert_eq!(ask(&site.app, uri, &[("cookie", "poz2_link=nope")]).await.status, StatusCode::BAD_REQUEST, "{uri}");
        }
        assert_eq!(site.fake.asked.lock().unwrap().len(), 1, "Steam is asked about the real one only");
        assert_eq!(file(&site.root), before);
    }

    #[tokio::test]
    async fn unproven_sign_ins_change_nothing() {
        let site = new_site();
        let mut answers = Vec::new();
        for (sig, change) in [("forged", None), ("good", Some(("id_res", "cancel"))), ("good", Some(("76561198", "7656119x")))] {
            let (cookie, back) = start(&site.app, &key(1), "Ann").await;
            let mut uri = returned(&back, ANN, sig);
            if let Some((from, to)) = change {
                uri = uri.replace(&encode(from), &encode(to));
            }
            answers.push(ask(&site.app, &uri, &[("cookie", &cookie)]).await.status);
        }
        assert_eq!(answers, [StatusCode::FORBIDDEN, StatusCode::BAD_REQUEST, StatusCode::BAD_REQUEST]);
        // An assertion Steam made for another site.
        let (cookie, back) = start(&site.app, &key(1), "Ann").await;
        let stolen = returned(&back, ANN, "good").replace(&encode(ORIGIN), &encode("https://evil.example"));
        assert_eq!(ask(&site.app, &stolen, &[("cookie", &cookie)]).await.status, StatusCode::BAD_REQUEST);

        *site.fake.steam_down.lock().unwrap() = true;
        assert_eq!(link(&site, &key(1), "Ann", ANN).await.status, StatusCode::BAD_GATEWAY);
        assert!(!site.root.join("identities.json").exists());
    }

    #[tokio::test]
    async fn without_relic_the_link_still_succeeds() {
        let site = new_site();
        *site.fake.relic_down.lock().unwrap() = true;
        let res = link(&site, &key(1), "Ann", ANN).await;
        assert_eq!(res.status, StatusCode::OK);
        assert!(res.body.contains("No ranking found"));
        let status = json(&site.app, &format!("/api/identity/status?pubkey={}", key(1))).await;
        assert_eq!((&status["verified"], &status["coh2_imported_rank"]), (&true.into(), &Value::Null));
        // Linking again once Relic is back brings the standings in.
        *site.fake.relic_down.lock().unwrap() = false;
        *site.fake.relic.lock().unwrap() = standings("Ann", 9);
        assert!(link(&site, &key(1), "Ann", ANN).await.body.contains("Rank 9"));
    }

    async fn status(site: &Site, pubkey: &str) -> Value {
        json(&site.app, &format!("/api/identity/status?pubkey={pubkey}")).await
    }

    #[tokio::test]
    async fn a_second_computer_joins_the_account_and_the_first_one_stays() {
        let site = new_site();
        let (first, second) = (key_pair(1).1, key_pair(2).1);
        *site.fake.relic.lock().unwrap() = standings("AnnOnSteam", 14);
        link_from_game(&site, 1, "Ann", ANN).await;
        let before = status(&site, &first).await;
        *site.fake.relic_down.lock().unwrap() = true;
        let res = link_from_game(&site, 2, "Player", ANN).await;
        assert_eq!(res.status, StatusCode::OK);
        for part in ["This computer is now linked", "Rank 14", "Your other computers keep working", "Linked computers", "First computer", "Linux PC", "This one"] {
            assert!(res.body.contains(part), "{part}: {}", res.body);
        }
        // Both are the same player: name, tag, rating, and verified.
        assert_eq!((&before["account_key"], &before["display_name"], &before["verified"]), (&first.clone().into(), &"Ann".into(), &true.into()));
        assert_eq!(status(&site, &first).await, before);
        assert_eq!(status(&site, &second).await, before);
        let file = file(&site.root);
        assert_eq!((&file["players"][&first]["revoked"], &file["players"][&second]["revoked"]), (&false.into(), &true.into()));
        let listed = file["players"][&first]["linked_devices"].as_array().unwrap();
        assert_eq!(listed.iter().map(|d| d["pubkey_hex"].as_str().unwrap()).collect::<Vec<_>>(), [&first, &second]);
    }

    #[tokio::test]
    async fn a_pasted_key_joins_no_account_that_there_is() {
        let site = new_site();
        link_from_game(&site, 1, "Ann", ANN).await;
        let before = file(&site.root);
        let res = link(&site, &key_pair(2).1, "Player", ANN).await;
        assert_eq!(res.status, StatusCode::CONFLICT);
        assert!(res.body.contains("Link Steam Account"), "{}", res.body);
        assert_eq!(file(&site.root), before);
    }

    /// Send the form of the list of computers.
    async fn remove(site: &Site, pass: &str, device: &str, from: &str) -> Answer {
        let req = Request::post("/link/devices/remove")
            .header("content-type", "application/x-www-form-urlencoded")
            .header("sec-fetch-site", from)
            .body(Body::from(format!("pass={pass}&device={device}")))
            .unwrap();
        let res = site.app.clone().oneshot(req).await.unwrap();
        let (status, headers) = (res.status(), res.headers().clone());
        let body = String::from_utf8(res.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
        Answer { status, headers, body }
    }

    fn pass_in(html: &str) -> Option<String> {
        Some(html.split("name=\"pass\" value=\"").nth(1)?.split('"').next()?.to_string())
    }

    /// Sign in to see the computers, without a key.
    async fn manage(site: &Site, steam_id: &str) -> Answer {
        let (cookie, back) = start_with(&site.app, "devices=1").await;
        ask(&site.app, &returned(&back, steam_id, "good"), &[("cookie", &cookie)]).await
    }

    #[tokio::test]
    async fn an_owner_sees_their_computers_and_removes_one() {
        let site = new_site();
        assert!(page(&site.app, "/link").await.contains("href=\"/auth/steam?devices=1\""));
        assert_eq!(manage(&site, ANN).await.status, StatusCode::NOT_FOUND, "nobody yet");
        assert!(!site.root.join("identities.json").exists());

        link_from_game(&site, 1, "Ann", ANN).await;
        link_from_game(&site, 3, "Bo", BO).await;
        let alone = manage(&site, ANN).await;
        assert!(alone.status == StatusCode::OK && pass_in(&alone.body).is_none(), "the only computer has no button");
        link_from_game(&site, 2, "", ANN).await;
        let id = |n: u8| poz2_web::identity::player_id(&key_pair(n).1).unwrap();
        let list = manage(&site, ANN).await;
        assert_eq!(list.headers[header::CACHE_CONTROL], "no-store");
        assert!(list.body.contains(&id(1)) && list.body.contains(&id(2)) && !list.body.contains(&id(3)), "{}", list.body);
        assert!(!list.body.contains(ANN) && !list.body.contains(&key_pair(1).1), "neither Steam ID nor key");

        // Somebody else's form, a made-up pass, and another player's computer.
        let before = file(&site.root);
        let pass = pass_in(&list.body).unwrap();
        for from in ["cross-site", "same-site", "none"] {
            assert_eq!(remove(&site, &pass, &id(2), from).await.status, StatusCode::FORBIDDEN, "{from}");
        }
        for made_up in ["", "x", &"0".repeat(64)] {
            assert_eq!(remove(&site, made_up, &id(2), "same-origin").await.status, StatusCode::BAD_REQUEST);
        }
        let res = remove(&site, &pass, &id(3), "same-origin").await;
        assert_eq!(res.status, StatusCode::CONFLICT);
        assert_eq!(file(&site.root), before);
        // Each answer has a new pass, and the old one is used up.
        assert_eq!(remove(&site, &pass, &id(2), "same-origin").await.status, StatusCode::BAD_REQUEST);
        let res = remove(&site, &pass_in(&res.body).unwrap(), &id(2), "same-origin").await;
        assert_eq!(res.status, StatusCode::OK, "{}", res.body);
        assert_eq!(res.headers[header::CONTENT_SECURITY_POLICY], CSP);
        assert!(res.body.contains("Computer removed") && res.body.contains(&id(1)) && !res.body.contains(&id(2)) && pass_in(&res.body).is_none());

        let gone = status(&site, &key_pair(2).1).await;
        assert_eq!((&gone["linked"], &gone["verified"], &gone["revoked"], &gone["display_name"]), (&false.into(), &false.into(), &true.into(), &Value::Null));
        assert_eq!(status(&site, &key_pair(1).1).await["verified"], true);
        // Following the address of the form leads back to the page.
        assert_eq!(ask(&site.app, "/link/devices/remove", &[]).await.headers[header::LOCATION], "/link");
    }

    #[tokio::test]
    async fn the_last_computer_stays_however_it_is_asked_for() {
        let site = new_site();
        let id = |n: u8| poz2_web::identity::player_id(&key_pair(n).1).unwrap();
        link_from_game(&site, 1, "Ann", ANN).await;
        link_from_game(&site, 2, "", ANN).await;
        let pass = pass_in(&manage(&site, ANN).await.body).unwrap();
        // The other one goes while the page is open.
        let mut all = file(&site.root);
        all["players"][key_pair(1).1]["linked_devices"].as_array_mut().unwrap().pop();
        std::fs::write(site.root.join("identities.json"), all.to_string()).unwrap();
        let res = remove(&site, &pass, &id(1), "same-origin").await;
        assert_eq!(res.status, StatusCode::CONFLICT);
        assert!(res.body.contains("last computer"), "{}", res.body);
        assert_eq!(status(&site, &key_pair(1).1).await["verified"], true);
    }

    #[tokio::test]
    async fn a_key_cannot_be_stolen_and_a_name_taken_twice_harms_nobody() {
        let site = new_site();
        link(&site, &key(1), "Ann", ANN).await;
        *site.fake.relic.lock().unwrap() = standings("Bo", 3);
        let res = link(&site, &key(2), "ANN", BO).await;
        assert_eq!(res.status, StatusCode::OK);
        let before = file(&site.root);
        assert_eq!(before["players"][key(1)]["display_name"], "Ann");
        assert_eq!(before["players"][key(1)]["revoked"], false);
        assert_eq!(before["players"][key(2)]["display_name"], "ANN");

        // Public keys are public: signing in as Bo with Ann's key must not take it over.
        let res = link(&site, &key(1), "Bo", BO).await;
        assert_eq!(res.status, StatusCode::CONFLICT);
        assert_eq!(file(&site.root), before);
    }

    #[tokio::test]
    async fn links_from_elsewhere_show_the_page_first() {
        let site = new_site();
        let uri = format!("/auth/steam?pubkey={}&name=A%26b", key(1));
        for from in ["cross-site", "same-site", "none"] {
            let res = ask(&site.app, &uri, &[("sec-fetch-site", from)]).await;
            assert_eq!(res.status, StatusCode::SEE_OTHER);
            assert_eq!(res.headers[header::LOCATION], format!("/link?pubkey={}&name=A%26b", key(1)), "{from}");
        }
        let res = ask(&site.app, &uri, &[("sec-fetch-site", "same-origin")]).await;
        assert!(res.headers[header::LOCATION].to_str().unwrap().starts_with("https://steamcommunity.com/"));
        for bad in ["", "?pubkey=ab", &format!("?pubkey={}", key(0xab).to_uppercase()), &format!("?pubkey={0}&pubkey={0}", key(1))] {
            assert_eq!(ask(&site.app, &format!("/auth/steam{bad}"), &[]).await.status, StatusCode::BAD_REQUEST, "{bad}");
        }
    }

    #[tokio::test]
    async fn the_way_back_is_the_public_url_or_the_host() {
        let fixed = new_site();
        assert!(start(&fixed.app, &key(1), "Ann").await.1.starts_with("https://poz2.example/auth/steam/callback?state="));
        let open = site_with(None, AppConfig::default());
        assert!(start(&open.app, &key(1), "Ann").await.1.starts_with("https://poz2.org/auth/"), "no host at all");
        for (headers, origin) in [
            (&[("host", "coh.example")][..], "https://coh.example"),
            (&[("host", "coh.example:8080"), ("x-forwarded-proto", "http")][..], "http://coh.example:8080"),
            (&[("host", "localhost:8080")][..], "http://localhost:8080"),
            (&[("host", "localhost.evil.example")][..], "https://localhost.evil.example"),
            (&[("host", "a/b?c")][..], "https://poz2.org"),
        ] {
            let res = ask(&open.app, &format!("/auth/steam?pubkey={}", key(1)), headers).await;
            let to = decode(res.headers[header::LOCATION].to_str().unwrap());
            assert!(to.contains(&format!("openid.realm={origin}/&")), "{origin}: {to}");
        }
        for (text, url) in [("https://poz2.org/", Some("https://poz2.org")), ("http://localhost:8080", Some("http://localhost:8080")), ("poz2.org", None), ("https://", None), ("https://a/b", None), ("ftp://a", None)] {
            assert_eq!(poz2_web::http::parse_public_url(text).ok().as_deref(), url, "{text}");
        }
    }

    #[tokio::test]
    async fn sign_ins_are_limited_per_address_and_need_a_ladder() {
        let limits = Limits { per_ip: 2, ..Limits::linking() };
        let site = site_with(Some(ORIGIN), AppConfig { linking: limits, ..AppConfig::default() });
        let uri = format!("/auth/steam?pubkey={}", key(1));
        for _ in 0..2 {
            assert_eq!(ask(&site.app, &uri, &[("x-real-ip", "203.0.113.7")]).await.status, StatusCode::SEE_OTHER);
        }
        let res = ask(&site.app, &uri, &[("x-real-ip", "203.0.113.7")]).await;
        assert_eq!(res.status, StatusCode::TOO_MANY_REQUESTS);
        assert!(res.headers.contains_key(header::RETRY_AFTER));
        assert_eq!(ask(&site.app, &uri, &[("x-real-ip", "203.0.113.8")]).await.status, StatusCode::SEE_OTHER);

        let root = temp_root();
        let without = app(&root, Limits::default());
        for uri in ["/link", &uri, "/auth/steam/callback?state=x", &format!("/api/identity/status?pubkey={}", key(1))] {
            assert_eq!(ask(&without, uri, &[]).await.status, StatusCode::NOT_FOUND, "{uri}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn the_ladder_shows_who_is_verified() {
        let site = new_site();
        let entry = |name: &str, faction: &str, elo: f64, wins: u32, losses: u32| {
            serde_json::json!({ "name": name, "faction": faction, "mode": "OneVOne", "elo": elo, "wins": wins, "losses": losses })
        };
        let ladder = serde_json::json!({ "entries": {
            "ann|soviet|1v1": entry("Ann", "soviet", 1200.0, 2, 1),
            "ann|german|1v1": entry("ann", "german", 1000.0, 1, 0),
            "bo|soviet|1v1": entry("Bo", "soviet", 900.0, 1, 1),
        }});
        std::fs::write(site.root.join("ladder.json"), ladder.to_string()).unwrap();
        let first = |v: &Value, list: &str, i: usize| v[list][i].clone();
        let ann = first(&json(&site.app, "/api/ladder?mode=1v1").await, "rows", 0);
        assert_eq!((&ann["verified"], &ann["country_code"], &ann["coh2_imported_rank"]), (&false.into(), &Value::Null, &Value::Null));
        assert_eq!(ann["global_elo"], 1150.0, "three games at 1200, one at 1000");

        *site.fake.relic.lock().unwrap() = standings("AnnOnSteam", 14);
        link(&site, &key(1), "Ann", ANN).await;
        let board = json(&site.app, "/api/ladder?mode=1v1").await;
        let ann = first(&board, "rows", 0);
        assert_eq!((&ann["verified"], &ann["country_code"], &ann["coh2_imported_rank"]), (&true.into(), &"US".into(), &14.into()));
        // Every field from before is still there.
        for (field, value) in [("position", Value::from(1)), ("name", "Ann".into()), ("army", "Soviet".into()), ("elo", 1200.into()), ("rank", 8.into()), ("wins", 2.into()), ("losses", 1.into()), ("streak", 0.into())] {
            assert_eq!(ann[field], value, "{field}");
        }
        assert_eq!(first(&board, "rows", 2)["verified"], false);
        let player = json(&site.app, "/api/ladder/player?name=ann").await;
        assert_eq!(first(&player, "ratings", 1)["verified"], true);
        assert_eq!(first(&player, "ratings", 1)["global_elo"], 1150.0);

        // The server's record of a key without a Steam account has a country at most.
        let mut known = file(&site.root);
        known["players"][key(3)] = serde_json::json!({ "pubkey_hex": key(3), "display_name": "Bo", "steam_id": null, "country_code": "DE", "coh2_imported_rank": 20 });
        known["players"][key(4)] = serde_json::json!({ "pubkey_hex": key(4), "display_name": "Ann", "country_code": "FR" });
        std::fs::write(site.root.join("identities.json"), known.to_string()).unwrap();
        let board = json(&site.app, "/api/ladder?mode=1v1").await;
        let bo = first(&board, "rows", 2);
        assert_eq!((&bo["verified"], &bo["country_code"], &bo["coh2_imported_rank"]), (&false.into(), &"DE".into(), &Value::Null));
        assert_eq!(first(&board, "rows", 0)["country_code"], "US", "the linked key's");

        // A damaged file costs the badges, not the board, and linking does not overwrite it.
        std::fs::write(site.root.join("identities.json"), "{ half").unwrap();
        assert_eq!(first(&json(&site.app, "/api/ladder?mode=1v1").await, "rows", 0)["verified"], false);
        assert_eq!(link(&site, &key(2), "Bo", BO).await.status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(std::fs::read_to_string(site.root.join("identities.json")).unwrap(), "{ half");
        assert!(page(&site.app, "/ladder").await.contains("href=\"/link\">Link Steam</a>"));
    }

    fn row(name: &str, faction: &str, elo: f64, wins: u32, pubkey: Option<&str>) -> Value {
        let mut row = serde_json::json!({ "name": name, "faction": faction, "mode": "OneVOne", "elo": elo, "wins": wins, "losses": 1 });
        if let Some(pubkey) = pubkey {
            row["pubkey_hex"] = pubkey.into();
        }
        row
    }

    fn write(site: &Site, file: &str, json: &Value) {
        std::fs::write(site.root.join(file), json.to_string()).unwrap();
    }

    fn tag(name: &str, n: u8) -> String {
        poz2_version::format_tag(name, &key(n))
    }

    fn names(list: &Value) -> Vec<String> {
        list.as_array().unwrap().iter().map(|item| item["name"].as_str().unwrap().to_string()).collect()
    }

    /// `/api/ladder/player` about `name`.
    async fn profile(site: &Site, name: &str) -> Value {
        json(&site.app, &format!("/api/ladder/player?name={}", encode(name))).await
    }

    #[tokio::test]
    async fn anybody_may_have_a_name_and_the_tag_tells_them_apart() {
        let site = new_site();
        // An unlinked key of the server has the name already, which stops nobody.
        write(&site, "identities.json", &serde_json::json!({ "players": { key(3): { "pubkey_hex": key(3), "display_name": "Ann" } } }));
        *site.fake.relic.lock().unwrap() = standings("AnnOnSteam", 14);
        let res = link(&site, &key(1), "Ann", ANN).await;
        assert!(res.status == StatusCode::OK && res.body.contains(&tag("Ann", 1)), "{}", res.body);
        assert!(!res.body.contains("belongs to another"), "{}", res.body);
        // Nor does a linked one.
        let res = link(&site, &key(2), "ANN", BO).await;
        assert_eq!(res.status, StatusCode::OK);
        assert!(res.body.contains("Other players are called ANN too") && res.body.contains(&tag("ANN", 2)), "{}", res.body);
        assert!(res.body.contains(&format!("href=\"/ladder?player={}\"", tag("ANN", 2).replace('#', "%23"))), "{}", res.body);
        let book = file(&site.root);
        for (n, name, linked) in [(1, "Ann", true), (2, "ANN", true), (3, "Ann", false)] {
            let status = json(&site.app, &format!("/api/identity/status?pubkey={}", key(n))).await;
            assert_eq!((&status["display_name"], &status["verified"]), (&name.into(), &linked.into()));
            assert_eq!(status["discriminator"], poz2_version::discriminator_from_pubkey(&key(n)).unwrap());
            assert_ne!(book["players"][key(n)]["revoked"], true);
        }

        // Both have CoH2 standings only. The unlinked one is not on the ladder.
        let board = json(&site.app, "/api/ladder?mode=1v1").await;
        let mut shown = names(&board["rows"]);
        shown.sort();
        let mut both = vec![tag("Ann", 1), tag("ANN", 2)];
        both.sort();
        assert_eq!(shown, both);
        let which = profile(&site, "ann").await;
        assert_eq!((&which["player"], &which["ratings"], &which["coh2_boards"]), (&Value::Null, &serde_json::json!([]), &serde_json::json!([])));
        let mut shown = names(&which["candidates"]);
        shown.sort();
        assert_eq!(shown, both);
        for n in [1, 2] {
            let one = profile(&site, &format!(" {} ", tag("aNN", n).replace('#', " # "))).await;
            assert_eq!(one["player_id"], poz2_web::identity::player_id(&key(n)).unwrap());
            assert_eq!((&one["player"]["verified"], &one["candidates"]), (&true.into(), &serde_json::json!([])));
            // A game that asks with its own key reads its own name as it is.
            let own = json(&site.app, &format!("/api/ladder/player?pubkey={}", key(n))).await;
            assert_eq!((&own["name"], &own["player"]["name"]), (&own["display_name"], &own["display_name"]));
        }
        // The third can be asked for as well.
        assert_eq!(profile(&site, &tag("Ann", 3)).await["display_name"], "Ann");
    }

    #[tokio::test]
    async fn players_of_one_name_have_their_own_ratings_and_matches() {
        let site = new_site();
        write(&site, "ladder.json", &serde_json::json!({ "entries": {
            "ann|soviet|1v1": row("Ann", "soviet", 1300.0, 5, Some(&key(1))),
            format!("{}|soviet|1v1", key(2)): row("ann", "soviet", 1100.0, 2, Some(&key(2))),
            "bo|german|1v1": row("Bo", "german", 1000.0, 1, None),
        }}));
        write(&site, "identities.json", &serde_json::json!({ "players": {
            key(1): { "pubkey_hex": key(1), "display_name": "Ann" }, key(2): { "pubkey_hex": key(2), "display_name": "ann" },
        }}));
        let player = |name: &str, team: u8| serde_json::json!({ "name": name, "faction": "soviet", "team": team, "old_elo": 1000.0, "new_elo": 1012.0 });
        let game = |at: u64, names: [&str; 2], keys: Value| {
            serde_json::json!({ "mode": "OneVOne", "map": "2p_x", "duration_secs": 9, "winning_team": 0, "ended_unix": at,
                "players": [player(names[0], 0), player(names[1], 1)], "player_keys": keys })
        };
        write(&site, "match_history.json", &serde_json::json!({ "matches": [
            game(1, ["Ann", "ann"], serde_json::json!([key(1), key(2)])),
            game(2, ["Bo", "ann"], serde_json::json!([null, key(2)])),
        ]}));

        let board = json(&site.app, "/api/ladder?mode=1v1").await;
        assert_eq!(names(&board["rows"]), [tag("Ann", 1), tag("ann", 2), "Bo".into()]);
        assert_eq!((&board["rows"][0]["display_name"], &board["rows"][0]["global_elo"]), (&"Ann".into(), &1300.0.into()));
        assert_eq!((&board["rows"][2]["player_id"], &board["rows"][2]["discriminator"]), (&Value::Null, &Value::Null));
        let found = async |text: &str| names(&json(&site.app, &format!("/api/ladder?search={}", encode(text))).await["rows"]);
        assert_eq!(found("ANN").await.len(), 2);
        assert_eq!(found(&tag("ANN", 2)).await, [tag("ann", 2)]);
        assert_eq!(found(&format!("ann#{}", poz2_web::identity::player_id(&key(1)).unwrap())).await, [tag("Ann", 1)]);
        let cut = tag("Ann", 2);
        assert!(found(&cut[..cut.len() - 1]).await.contains(&tag("ann", 2)), "while it is typed");
        assert!(found("Bo#1234").await.is_empty() && found("#").await.len() == 2);

        let which = profile(&site, "Ann").await;
        assert_eq!(names(&which["candidates"]), [tag("Ann", 1), tag("ann", 2)], "the best first");
        for (n, position, matches) in [(1, 1, 1), (2, 2, 2)] {
            let one = profile(&site, &tag("Ann", n)).await;
            assert_eq!((one["ratings"].as_array().unwrap().len(), &one["ratings"][0]["position"]), (1, &position.into()));
            assert_eq!(one["matches"].as_array().unwrap().len(), matches);
        }
        assert_eq!(names(&json(&site.app, "/api/matches").await["matches"][1]["players"]), [tag("Ann", 1), tag("ann", 2)]);
        let matches = async |name: &str| json(&site.app, &format!("/api/matches?name={}", encode(name))).await["matches"].as_array().unwrap().len();
        assert_eq!((matches("ann").await, matches(&tag("ann", 1)).await, matches("Bo").await), (2, 1, 1));
        // To the first one, only the other has a tag.
        let own = json(&site.app, &format!("/api/ladder/player?pubkey={}", key(1))).await;
        assert_eq!(names(&own["matches"][0]["players"]), ["Ann".to_string(), tag("ann", 2)]);

        // Nothing here tells a key, by which a player could be invited or passed off for.
        for uri in ["/api/ladder?mode=1v1", "/api/matches", "/api/ladder/player?name=ann", &format!("/api/ladder/player?pubkey={}", key(1))] {
            assert!(!ask(&site.app, uri, &[]).await.body.contains(&key(1)), "{uri}");
        }
        // Somebody whose name looks like a tag of another gets one on top.
        let mut book = file(&site.root);
        book["players"][key(2)]["display_name"] = tag("Ann", 1).into();
        write(&site, "identities.json", &book);
        assert_eq!(profile(&site, &tag("Ann", 1)).await["player_id"], poz2_web::identity::player_id(&key(1)).unwrap());
        assert_eq!(names(&json(&site.app, "/api/ladder?mode=1v1").await["rows"])[1], tag(&tag("Ann", 1), 2));
    }

    /// `ladder.json` and `match_history.json` of v0.98 have no keys. `poz2-server` writes them in
    /// when it is updated, and until then the site reads them the same way.
    #[tokio::test]
    async fn rows_from_before_keys_belong_to_the_first_holder_of_the_name() {
        let site = new_site();
        write(&site, "ladder.json", &serde_json::json!({ "entries": { "ann|soviet|1v1": row("Ann", "soviet", 1300.0, 5, None) } }));
        write(&site, "match_history.json", &serde_json::json!({ "matches": [{
            "mode": "OneVOne", "map": "2p_x", "duration_secs": 9, "winning_team": 0, "ended_unix": 1,
            "players": [{ "name": "Ann", "faction": "soviet", "team": 0, "old_elo": 1000.0, "new_elo": 1012.0 }],
        }]}));
        assert_eq!(profile(&site, "ann").await["ratings"][0]["wins"], 5, "nobody holds the name");
        // The clock of the sign-ins counts whole seconds, and equal ones go by the key.
        let mut keys = [1, 2].map(|n| (key_pair(n).1, n));
        keys.sort();
        let tag = |at: usize| poz2_version::format_tag("Ann", &keys[at].0);
        link_from_game(&site, keys[0].1, "Ann", ANN).await;
        link_from_game(&site, keys[1].1, "Ann", BO).await;
        let first = profile(&site, &tag(0)).await;
        assert_eq!((&first["ratings"][0]["wins"], first["matches"].as_array().unwrap().len()), (&5.into(), 1));
        let second = profile(&site, &tag(1)).await;
        assert_eq!((&second["ratings"], &second["matches"]), (&serde_json::json!([]), &serde_json::json!([])));

        // The first one plays on two computers: one row, whichever key is in it.
        link_from_game(&site, 4, "Ann", ANN).await;
        for n in [keys[0].1, 4] {
            let rows = serde_json::json!({ "entries": { "ann|soviet|1v1": row("Ann", "soviet", 1300.0, 5, Some(&key_pair(n).1)) } });
            write(&site, "ladder.json", &rows);
            let ann = profile(&site, &tag(0)).await;
            assert_eq!((&ann["ratings"][0]["wins"], &ann["player_id"]), (&5.into(), &first["player_id"]), "{n}");
            let by_key = json(&site.app, &format!("/api/ladder/player?pubkey={}", key_pair(n).1)).await;
            assert_eq!((&by_key["ratings"][0]["wins"], &by_key["player_id"]), (&5.into(), &first["player_id"]), "{n}");
        }
    }

    #[tokio::test]
    async fn linking_brings_the_coh2_boards_and_matches_to_the_ladder() {
        let site = new_site();
        *site.fake.relic.lock().unwrap() = parse_standings(RELIC_STAT, ANN).unwrap();
        *site.fake.history.lock().unwrap() = Some(RELIC_HISTORY.to_vec());
        let res = link(&site, &key(1), "Ann & Co", ANN).await;
        assert_eq!(res.status, StatusCode::OK, "{}", res.body);
        for part in ["5 CoH2 boards, 4 recent CoH2 matches", "href=\"/ladder?player=Ann%20%26%20Co\"", "Rank 14"] {
            assert!(res.body.contains(part), "{part}: {}", res.body);
        }
        assert!(!res.body.contains("did not answer"));

        let stored = file(&site.root)["players"][key(1)].clone();
        assert_eq!(
            stored["coh2_boards"][1],
            serde_json::json!({
                "mode": "1v1", "army": "Wehrmacht", "rank": 14, "best_rank": 15, "leaderboard_rank": 212,
                "wins": 60, "losses": 40, "streak": 3, "drops": 2, "disputes": 1,
            })
        );
        assert_eq!(
            stored["coh2_recent_matches"][1],
            serde_json::json!({
                "match_id": 9001, "started_epoch_secs": 1_794_978_862, "finished_epoch_secs": 1_794_979_206,
                "map_name": "Crossing In The Woods", "mode": "1v1", "army": "Wehrmacht", "won": true,
                "duration_secs": 344, "source": "coh2",
            })
        );

        // Nobody has played here, and there is no ladder file at all: the player still shows,
        // also to a site started anew on the same folder.
        let store = Store::open(site.root.join("bugs")).unwrap();
        let again = site_with_links(store, AppConfig::default(), None, Some(Ladder::new(&site.root)), None, LinkConfig::default());
        let id = poz2_web::identity::player_id(&key(1)).unwrap();
        let tag = poz2_version::discriminator_from_pubkey(&key(1)).unwrap();
        for app in [&site.app, &again] {
            let ann = json(app, "/api/ladder/player?name=ann%20%26%20co").await;
            assert_eq!(
                ann["player"],
                serde_json::json!({ "name": "Ann & Co", "display_name": "Ann & Co", "player_id": id, "discriminator": tag, "verified": true, "country_code": "US", "coh2_imported_rank": 14, "coh2_imported_elo": 1540.0 })
            );
            assert_eq!((&ann["ratings"], &ann["matches"]), (&serde_json::json!([]), &serde_json::json!([])));
            assert_eq!((&ann["coh2_boards"], &ann["coh2_recent_matches"]), (&stored["coh2_boards"], &stored["coh2_recent_matches"]));
            let board = json(app, "/api/ladder?mode=1v1").await;
            assert_eq!(
                board["rows"],
                serde_json::json!([{
                    "position": 1, "name": "Ann & Co", "display_name": "Ann & Co", "player_id": id, "discriminator": tag, "faction": "german", "army": "Wehrmacht", "mode": "1v1", "elo": 1540,
                    "rank": 14, "wins": 0, "losses": 0, "streak": 0, "verified": true, "country_code": "US",
                    "global_elo": 1540.0, "coh2_imported_rank": 14, "coh2_seed": true,
                }])
            );
            assert_eq!(board["newcomers"], serde_json::json!([]), "nobody is listed twice");
            assert_eq!(json(app, "/api/ladder?search=nobody").await["rows"], serde_json::json!([]));

            // The key finds the same record as the name, and counts for more.
            for uri in ["", "&name=nobody"] {
                assert_eq!(json(app, &format!("/api/ladder/player?pubkey={}{uri}", key(1))).await, ann);
            }
            let unknown = json(app, &format!("/api/ladder/player?pubkey={}", key(9))).await;
            assert_eq!((&unknown["name"], &unknown["player"], &unknown["coh2_boards"]), (&Value::Null, &Value::Null, &serde_json::json!([])));
            for uri in ["/api/ladder/player?pubkey=abc", "/api/ladder/player?pubkey=../../etc", "/api/ladder/player"] {
                assert_eq!(ask(app, uri, &[]).await.status, StatusCode::BAD_REQUEST, "{uri}");
            }
        }
        let nobody = json(&site.app, "/api/ladder/player?name=nobody").await;
        assert_eq!((&nobody["player"], &nobody["coh2_boards"]), (&Value::Null, &serde_json::json!([])));

        // With a rating here the player is on a board, and keeps the CoH2 record.
        let ladder = serde_json::json!({ "entries": { "a": { "name": "Ann & Co", "faction": "aef", "mode": "TwoVTwo", "elo": 1000.0, "wins": 1, "losses": 0 } } });
        std::fs::write(site.root.join("ladder.json"), ladder.to_string()).unwrap();
        assert_eq!(json(&site.app, "/api/ladder?mode=1v1").await["newcomers"], serde_json::json!([]));
        let ann = json(&site.app, "/api/ladder/player?name=Ann%20%26%20Co").await;
        assert_eq!((ann["ratings"].as_array().unwrap().len(), ann["coh2_boards"].as_array().unwrap().len()), (1, 5));
        // Only the queue they have not played yet shows them seeded.
        for (mode, seeded) in [("1v1", true), ("2v2", false)] {
            let rows = json(&site.app, &format!("/api/ladder?mode={mode}")).await["rows"].clone();
            assert_eq!((rows.as_array().unwrap().len(), &rows[0]["coh2_seed"]), (1, &Value::Bool(seeded)), "{mode}");
        }
    }

    #[tokio::test]
    async fn the_steam_name_replaces_the_default_name() {
        let site = new_site();
        *site.fake.relic.lock().unwrap() = parse_standings(RELIC_STAT, ANN).unwrap();
        let status = async |k: u8| json(&site.app, &format!("/api/identity/status?pubkey={}", key(k))).await;
        assert_eq!(link(&site, &key(1), "commander", ANN).await.status, StatusCode::OK);
        let ann = status(1).await;
        let steam_name = ann["steam_name"].as_str().unwrap().to_string();
        assert!(!steam_name.is_empty() && !steam_name.eq_ignore_ascii_case("Commander"));
        assert_eq!(ann["display_name"], ann["steam_name"]);

        // A link from before this rule is put right by linking again.
        let path = site.root.join("identities.json");
        let mut old = file(&site.root);
        old["players"][key(1)]["display_name"] = "Commander".into();
        std::fs::write(&path, old.to_string()).unwrap();
        assert_eq!(status(1).await["display_name"], "Commander");
        assert_eq!(link(&site, &key(1), "Commander", ANN).await.status, StatusCode::OK);
        assert_eq!(status(1).await["display_name"], *steam_name);
        assert_eq!(json(&site.app, "/api/ladder?mode=1v1").await["rows"][0]["name"], *steam_name);
    }

    /// `Commander` in a link is a game that was never told a name, so it is the same as none.
    #[tokio::test]
    async fn commander_is_nobodys_name() {
        let site = new_site();
        for name in ["Commander", "%20cOMMANDER%20"] {
            let res = ask(&site.app, &format!("/link?pubkey={}&name={name}", key(1)), &[]).await;
            assert_eq!(res.status, StatusCode::OK);
            assert!(res.body.contains("Your Steam name, or the one you linked before"), "{}", res.body);
            assert!(!res.body.to_lowercase().contains("commander"), "{}", res.body);
        }
        // Not even with that name on Steam.
        *site.fake.relic.lock().unwrap() = standings("Commander", 12);
        assert_eq!(link(&site, &key(1), "Commander", ANN).await.status, StatusCode::OK);
        let ann = file(&site.root)["players"][key(1)].clone();
        assert_eq!(ann["display_name"], format!("Player {}", ann["player_id"].as_str().unwrap()));
    }

    fn now() -> u64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()
    }

    /// A real key pair: the secret half and the public one in hex.
    fn key_pair(n: u8) -> ([u8; 32], String) {
        let secret = poz2_version::release::SecretKey::from_hex(&key(n)).unwrap();
        ([n; 32], poz2_version::release::hex(&secret.public_key()))
    }

    const PROVEN: &str = "Client key signature verified";

    #[tokio::test]
    async fn a_link_signed_by_the_game_is_shown_as_verified_to_the_end() {
        let site = new_site();
        *site.fake.relic.lock().unwrap() = standings("AnnOnSteam", 12);
        let (seed, pubkey) = key_pair(1);
        let ts = now() - 60;
        let sig = poz2_version::sign_link_proof(&seed, ts);
        let query = format!("pubkey={pubkey}&name=Ann&ts={ts}&sig={sig}");
        let res = ask(&site.app, &format!("/link?{query}"), &[]).await;
        assert_eq!(res.status, StatusCode::OK);
        assert!(res.body.contains(PROVEN), "{}", res.body);
        // The proof goes along to the sign-in, and through our own page when that was skipped.
        let on = format!("/auth/steam?{query}");
        assert!(res.body.contains(&format!("href=\"{}\"", on.replace('&', "&amp;"))), "{}", res.body);
        let res = ask(&site.app, &on, &[("sec-fetch-site", "cross-site")]).await;
        assert_eq!(res.headers[header::LOCATION].to_str().unwrap(), format!("/link?{query}"));

        let (cookie, back) = start_with(&site.app, &query).await;
        let res = ask(&site.app, &returned(&back, ANN, "good"), &[("cookie", &cookie)]).await;
        assert_eq!(res.status, StatusCode::OK, "{}", res.body);
        assert!(res.body.contains(PROVEN) && res.body.contains("Steam account linked"), "{}", res.body);

        // Without a proof all works as before, and nothing claims there was one.
        let res = ask(&site.app, &format!("/link?pubkey={pubkey}&name=Ann"), &[]).await;
        assert!(res.status == StatusCode::OK && !res.body.contains(PROVEN));
        let res = link(&site, &pubkey, "Ann", ANN).await;
        assert!(res.status == StatusCode::OK && !res.body.contains(PROVEN));
        // The other address of the start.
        let res = ask(&site.app, &format!("/link/start?{query}"), &[]).await;
        assert_eq!(res.status, StatusCode::SEE_OTHER);
        assert!(res.headers[header::LOCATION].to_str().unwrap().starts_with("https://steamcommunity.com/openid/login?"));
    }

    #[tokio::test]
    async fn a_proof_that_does_not_hold_leads_nowhere() {
        let site = new_site();
        let ((mine, pubkey), (other, other_pubkey)) = (key_pair(1), key_pair(2));
        let t = now();
        let sign = |seed: &[u8; 32], ts: u64| poz2_version::sign_link_proof(seed, ts);
        let good = sign(&mine, t);
        let proofs = [
            ("forged", format!("pubkey={pubkey}&ts={t}&sig={}", sign(&other, t))),
            ("for another key", format!("pubkey={other_pubkey}&ts={t}&sig={good}")),
            ("for another time", format!("pubkey={pubkey}&ts={}&sig={good}", t - 1)),
            ("expired", format!("pubkey={pubkey}&ts={}&sig={}", t - 960, sign(&mine, t - 960))),
            ("from the future", format!("pubkey={pubkey}&ts={}&sig={}", t + 960, sign(&mine, t + 960))),
            ("without a time", format!("pubkey={pubkey}&sig={good}")),
            ("without a signature", format!("pubkey={pubkey}&ts={t}")),
            ("twice", format!("pubkey={pubkey}&ts={t}&sig={good}&sig={good}")),
            ("empty", format!("pubkey={pubkey}&ts=&sig=")),
            ("cut off", format!("pubkey={pubkey}&ts={t}&sig={}", &good[..100])),
            ("no number", format!("pubkey={pubkey}&ts=soon&sig={good}")),
            ("without a key", format!("ts={t}&sig={good}")),
        ];
        for (what, query) in proofs {
            for path in ["/link", "/link/start", "/auth/steam"] {
                let res = ask(&site.app, &format!("{path}?{query}"), &[]).await;
                assert_eq!(res.status, StatusCode::BAD_REQUEST, "{what} on {path}");
                assert!(!res.body.contains(PROVEN) && !res.headers.contains_key(header::SET_COOKIE), "{what} on {path}");
            }
        }
        assert!(!site.root.join("identities.json").exists());
    }

    #[tokio::test]
    async fn a_player_may_take_the_steam_name_over_their_own() {
        let site = new_site();
        *site.fake.relic.lock().unwrap() = parse_standings(RELIC_STAT, ANN).unwrap();
        let shown = async || json(&site.app, &format!("/api/identity/status?pubkey={}", key(1))).await;
        assert_eq!(link(&site, &key(1), "Rifleman", ANN).await.status, StatusCode::OK);
        assert_eq!(shown().await["display_name"], "Rifleman");
        let (cookie, back) = start_with(&site.app, &format!("pubkey={}&name=Rifleman&use_steam_name=1", key(1))).await;
        let res = ask(&site.app, &returned(&back, ANN, "good"), &[("cookie", &cookie)]).await;
        assert_eq!(res.status, StatusCode::OK, "{}", res.body);
        let ann = shown().await;
        assert_eq!(ann["display_name"], ann["steam_name"]);
    }

    #[tokio::test]
    async fn a_silent_relic_costs_neither_the_link_nor_the_record() {
        let site = new_site();
        // The standings come, the history does not.
        *site.fake.relic.lock().unwrap() = parse_standings(RELIC_STAT, ANN).unwrap();
        let res = link_from_game(&site, 1, "Ann", ANN).await;
        assert_eq!(res.status, StatusCode::OK);
        assert!(res.body.contains("5 CoH2 boards, 0 recent CoH2 matches") && res.body.contains("did not answer completely"), "{}", res.body);
        // Relic turned the history down, as it does for an endpoint it has retired.
        *site.fake.history.lock().unwrap() = Some(br#"{"result":{"code":12, "message":"ENDPOINT_IS_DEPRECATED"}}"#.to_vec());
        assert_eq!(link_from_game(&site, 1, "Ann", ANN).await.status, StatusCode::OK);
        // Linking again brings it in.
        *site.fake.history.lock().unwrap() = Some(RELIC_HISTORY.to_vec());
        assert!(link_from_game(&site, 1, "Ann", ANN).await.body.contains("5 CoH2 boards, 4 recent CoH2 matches"));
        let before = json(&site.app, "/api/ladder/player?name=Ann").await;

        // Nothing answers while a second computer joins: the record stays as it is.
        *site.fake.relic_down.lock().unwrap() = true;
        let res = link_from_game(&site, 2, "Player", ANN).await;
        assert!(res.body.contains("This computer is now linked") && res.body.contains("5 CoH2 boards, 4 recent CoH2 matches"), "{}", res.body);
        let after = json(&site.app, "/api/ladder/player?name=Ann").await;
        assert_eq!((&after["display_name"], &after["player"]["coh2_imported_elo"]), (&before["display_name"], &before["player"]["coh2_imported_elo"]));
        assert_eq!((&after["coh2_boards"], &after["coh2_recent_matches"]), (&before["coh2_boards"], &before["coh2_recent_matches"]));
        assert_eq!(after["player_id"], before["player_id"], "and so do the ID and the tag");
        assert_eq!(json(&site.app, "/api/ladder").await["rows"].as_array().unwrap().len(), 1, "not the added key too");
    }

    #[tokio::test]
    async fn the_ladder_page_has_a_place_for_coh2_records() {
        let site = new_site();
        let html = page(&site.app, "/ladder").await;
        let script = ask(&site.app, "/ladder.js", &[]).await.body;
        for id in ["newcomers", "newcomer-list", "coh2", "coh2-rows"] {
            assert!(html.contains(&format!("id=\"{id}\"")) && script.contains(&format!("$(\"{id}\")")), "{id}");
        }
        assert!(script.contains("coh2_boards") && script.contains("coh2_recent_matches") && !script.contains("innerHTML"));
    }
}
