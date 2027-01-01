//! The encyclopedia over HTTP: the real router, driven in-process.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header};
use http_body_util::BodyExt;
use poz2_sim::{ArmyStatsDb, VetRankModifiers, stats_export};
use poz2_web::encyclopedia::Codex;
use poz2_web::{AppConfig, Limits, Store, router};
use serde_json::Value;
use tower::ServiceExt;

/// A site with nothing but its data folder, which goes when it goes.
struct Site(Router, PathBuf);

impl Site {
    fn new(cfg: AppConfig) -> Self {
        static SEQ: AtomicU32 = AtomicU32::new(0);
        let name = format!("poz2-web-codex-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed));
        let root = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&root);
        Self(router(Store::open(&root).unwrap(), cfg), root)
    }

    async fn ask(&self, uri: &str, headers: &[(&str, &str)]) -> (StatusCode, HeaderMap, String) {
        let mut req = Request::get(uri);
        for (name, value) in headers {
            req = req.header(*name, *value);
        }
        let res = self.0.clone().oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
        let (status, headers) = (res.status(), res.headers().clone());
        let body = res.into_body().collect().await.unwrap().to_bytes().to_vec();
        (status, headers, String::from_utf8(body).unwrap())
    }

    async fn json(&self, uri: &str) -> Value {
        let (status, _, body) = self.ask(uri, &[]).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        serde_json::from_str(&body).unwrap()
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.1);
    }
}

fn duelling(per_ip: usize, global: usize) -> AppConfig {
    let minute = Duration::from_secs(60);
    AppConfig { dueling: Limits { per_ip, per_ip_window: minute, global, global_window: minute }, ..AppConfig::default() }
}

const VERSUS: &str = "a=soviet_conscripts&b=ostheer_grenadiers";

#[tokio::test]
async fn the_units_of_all_five_armies_have_curves() {
    let site = Site::new(AppConfig::default());
    let index = site.json("/api/encyclopedia/units").await;
    let mut armies: HashMap<&str, usize> = HashMap::new();
    for unit in index["units"].as_array().unwrap() {
        let curve = unit["fire"]["infantry"].as_array().unwrap();
        assert_eq!(curve.len(), unit["fire"]["armor"].as_array().unwrap().len());
        let hurts = curve.iter().any(|dps| dps.as_f64().unwrap() > 0.0);
        *armies.entry(unit["army"].as_str().unwrap()).or_default() += usize::from(hurts);
        assert!(unit["base"]["squad_hp"].as_f64().unwrap() > 0.0, "{}", unit["id"]);
    }
    let mut names: Vec<_> = armies.keys().copied().collect();
    names.sort_unstable();
    assert_eq!(names, ["british", "okw", "ostheer", "soviet", "usf"]);
    assert!(armies.values().all(|hurting| *hurting >= 10), "{armies:?}");
    assert_eq!(index["source"], "offline_estimates");
}

#[tokio::test]
async fn a_browser_that_has_the_units_is_told_so() {
    let site = Site::new(AppConfig::default());
    for uri in ["/api/encyclopedia/units", "/api/encyclopedia/units/okw_volksgrenadiers"] {
        let (status, headers, body) = site.ask(uri, &[]).await;
        assert_eq!((status, &headers[header::CONTENT_TYPE]), (StatusCode::OK, &"application/json".parse().unwrap()));
        let tag = headers[header::ETAG].to_str().unwrap().to_string();
        for known in [tag.clone(), format!("W/{tag}"), format!("\"other\", {tag}")] {
            let (status, _, again) = site.ask(uri, &[("if-none-match", &known)]).await;
            assert_eq!((status, again.len()), (StatusCode::NOT_MODIFIED, 0), "{known}");
        }
        assert_eq!(site.ask(uri, &[("if-none-match", "\"other\"")]).await.2, body);
    }
    let (status, _, body) = site.ask("/api/encyclopedia/units/soviet_space_marines", &[]).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

#[tokio::test]
async fn a_link_names_its_units() {
    let site = Site::new(AppConfig::default());
    for (query, title, marks) in [
        ("", "Unit Encyclopedia", r#"data-unit="" data-a="" data-b="""#),
        ("?unit=soviet_conscripts", "Conscript Squad", r#"data-unit="soviet_conscripts""#),
        ("?unit=conscript_squad_mp&vet=2", "Conscript Squad", r#"data-unit="soviet_conscripts""#),
        ("?a=soviet_conscripts&b=ostheer_grenadiers", "Conscript Squad vs Grenadier Squad", r#"data-a="soviet_conscripts" data-b="ostheer_grenadiers""#),
        ("?a=soviet_conscripts&b=nobody", "Conscript Squad", r#"data-a="soviet_conscripts" data-b="""#),
    ] {
        let (status, headers, html) = site.ask(&format!("/encyclopedia{query}"), &[]).await;
        assert_eq!(status, StatusCode::OK, "{query}");
        let csp = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
        assert!(csp.contains("script-src 'self';") && csp.contains("font-src 'self';") && !csp.contains("unsafe"), "{csp}");
        assert!(html.contains(&format!("<title>{title} | POZ2 Encyclopedia</title>")), "{query}");
        assert!(html.contains(&format!("property=\"og:title\" content=\"{title} | POZ2 Encyclopedia\"")), "{query}");
        assert!(html.contains(marks), "{query}");
        assert!(!html.contains("<!--"), "{query}: an open mark");
    }
}

#[tokio::test]
async fn nothing_of_the_address_reaches_the_page() {
    let site = Site::new(AppConfig::default());
    let evil = "%3Cscript%3Ealert(1)%3C%2Fscript%3E%22%20onload%3Dalert(1)%20x%3D%22";
    let plain = site.ask("/encyclopedia", &[]).await.2;
    for query in [format!("unit={evil}"), format!("a={evil}&b={evil}"), format!("{evil}={evil}&range={evil}"), "unit=%FF%00&a=%".into()] {
        let (status, _, html) = site.ask(&format!("/encyclopedia?{query}"), &[]).await;
        assert_eq!((status, &html), (StatusCode::OK, &plain), "{query}");
    }
    // In what the API answers it stays text, and is not served as anything a browser would run.
    for uri in [format!("/api/encyclopedia/units/{evil}"), format!("/api/encyclopedia/duel?a={evil}&b=ostheer_grenadiers")] {
        let (status, headers, body) = site.ask(&uri, &[]).await;
        assert!(status.is_client_error() && !body.contains("alert"), "{body}");
        assert_eq!(headers[header::CONTENT_TYPE], "application/json");
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    }
}

/// Everything the page loads comes from the site, and the script writes text, never HTML.
#[tokio::test]
async fn the_page_asks_nobody_else() {
    let site = Site::new(AppConfig::default());
    let html = site.ask("/encyclopedia", &[]).await.2;
    let (status, headers, js) = site.ask("/encyclopedia.js", &[]).await;
    assert_eq!((status, headers[header::CONTENT_TYPE].to_str().unwrap()), (StatusCode::OK, "text/javascript; charset=utf-8"));
    for dangerous in ["innerHTML", "outerHTML", "insertAdjacentHTML", "document.write", "eval(", "new Function", "DOMParser"] {
        assert!(!js.contains(dangerous), "{dangerous}");
    }
    // The one foreign address is the name of the SVG language.
    assert_eq!(js.matches("http://").count() + js.matches("https://").count(), js.matches("http://www.w3.org/2000/svg").count());
    for tag in html.split('<').filter(|t| t.starts_with("script") || t.starts_with("link") || t.starts_with("img")) {
        assert!(tag.contains("src=\"/") || tag.contains("href=\"/") || tag.contains("href=\"data:,\""), "{tag}");
    }
}

#[tokio::test]
async fn a_duel_takes_what_the_page_offers() {
    let site = Site::new(AppConfig::default());
    let uri = format!("/api/encyclopedia/duel?{VERSUS}&range=20&cover_b=heavy&models_a=3");
    let report = site.json(&uri).await;
    assert_eq!((&report["fights"], &report["range"]), (&20.into(), &20.into()));
    assert_eq!((&report["a"]["id"], &report["a"]["models"]), (&"soviet_conscripts".into(), &3.into()));
    assert!(report["b"]["wins"].as_u64() > report["a"]["wins"].as_u64(), "half a squad against heavy cover: {report}");
    assert_eq!(site.json(&format!("/api/encyclopedia/duel?{VERSUS}&range=closing")).await["range"], Value::Null);

    for (query, why) in [
        ("a=soviet_conscripts", "b is not a unit"),
        ("a=nobody&b=ostheer_grenadiers", "a is not a unit"),
        (&format!("{VERSUS}&range=0"), "range is a whole number"),
        (&format!("{VERSUS}&range=81"), "range is a whole number"),
        (&format!("{VERSUS}&range=15.5"), "range is a whole number"),
        (&format!("{VERSUS}&range=99999999999999999999"), "range is a whole number"),
        (&format!("{VERSUS}&vet_a=4"), "vet_a is a whole number from 0 to 3"),
        (&format!("{VERSUS}&cover_a=bunker"), "cover_a is open, light or heavy"),
        (&format!("{VERSUS}&models_b=0"), "models_b is a whole number from 1 to 4"),
        (&format!("{VERSUS}&models_b=400"), "models_b is a whole number from 1 to 4"),
    ] {
        let (status, _, body) = site.ask(&format!("/api/encyclopedia/duel?{query}"), &[]).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}");
        assert!(body.contains(why), "{query}: {body}");
    }
    // Nobody gets to ask for more fights.
    assert_eq!(site.json(&format!("/api/encyclopedia/duel?{VERSUS}&range=21&seeds=5000&max_secs=9999")).await["fights"], 20);
}

#[tokio::test]
async fn duels_are_limited_by_address_and_for_the_whole_site() {
    let site = Site::new(duelling(2, 3));
    let duel = async |range: u32, ip: &str| {
        site.ask(&format!("/api/encyclopedia/duel?{VERSUS}&range={range}&vet_a=1"), &[("x-real-ip", ip)]).await
    };
    for range in [30, 31] {
        assert_eq!(duel(range, "203.0.113.1").await.0, StatusCode::OK);
    }
    let (status, headers, body) = duel(32, "203.0.113.1").await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
    assert!(headers.contains_key(header::RETRY_AFTER));
    // What is known already costs nothing.
    assert_eq!(duel(30, "203.0.113.1").await.0, StatusCode::OK);
    assert_eq!(duel(32, "203.0.113.2").await.0, StatusCode::OK, "another address");
    assert_eq!(duel(33, "203.0.113.3").await.0, StatusCode::TOO_MANY_REQUESTS, "the whole site");
}

/// Fights that take too long are given up, and give their place back.
#[tokio::test]
async fn a_duel_has_a_deadline() {
    let cfg = AppConfig { duel_timeout: Duration::from_millis(1), ..AppConfig::default() };
    let site = Site::new(cfg);
    // Warm, so that only the fights are timed.
    site.json("/api/encyclopedia/units").await;
    let began = Instant::now();
    for range in [40, 41, 42, 43] {
        let uri = format!("/api/encyclopedia/duel?a=ostheer_tiger_pzkpfw_vi&b=soviet_is_2_heavy_tank&range={range}");
        let (status, headers, body) = site.ask(&uri, &[]).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
        assert!(headers.contains_key(header::RETRY_AFTER) && body.contains("too long"), "{body}");
    }
    assert!(began.elapsed() < Duration::from_secs(20), "the fights went on: {:?}", began.elapsed());
}

/// A site with somebody's exported stats. They are made up: no game is needed for this.
fn exported() -> AppConfig {
    let mut stats = ArmyStatsDb::defaults();
    let osttruppen = stats.roster_units.values_mut().chain(stats.doctrine_units.values_mut());
    for unit in osttruppen.filter(|u| u.retail_squad == "ostruppen_squad_mp") {
        unit.hp_per_model = 77.0;
        unit.help_text = "Words that stay at home.".into();
    }
    // Ranks that cost no experience would all be there when the first shot falls.
    let rank = |rank: u8| VetRankModifiers { rank, xp_required: 1e4, accuracy_mult: 1.1, ..VetRankModifiers::default() };
    stats.soviet_conscript.vet_ranks = (1..=3).map(rank).collect();
    let path = std::env::temp_dir().join(format!("poz2-web-stats-{}.json", std::process::id()));
    std::fs::write(&path, stats_export::to_json(&stats).unwrap()).unwrap();
    let codex = Codex::open(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    AppConfig { codex, ..AppConfig::default() }
}

/// The page says whose numbers it shows, and shows those.
#[tokio::test]
async fn a_site_says_whose_numbers_it_has() {
    let (estimates, retail) = (Site::new(AppConfig::default()), Site::new(exported()));
    let (honest, real) = ("These are estimates, not the retail game&rsquo;s values.", "Real Company of Heroes 2 combat stats");
    let html = estimates.ask("/encyclopedia?unit=soviet_conscripts", &[]).await.2;
    assert!(html.contains(honest) && !html.contains(real));
    let html = retail.ask("/encyclopedia?unit=soviet_conscripts", &[]).await.2;
    assert!(html.contains(real) && !html.contains(honest) && !html.contains("<!--"));

    let index = retail.json("/api/encyclopedia/units").await;
    assert_eq!(index["source"], "retail");
    assert!(!index.to_string().contains("stay at home"));
    let units = index["units"].as_array().unwrap();
    assert!(units.iter().all(|u| u["shared"]["gun"] == serde_json::json!([]) && u["shared"]["body"] == serde_json::json!([])));
    let of = |index: &Value, id: &str| index["units"].as_array().unwrap().iter().find(|u| u["id"] == id).unwrap().clone();
    assert_eq!(of(&index, "ostheer_osttruppen_squad")["base"]["hp"], 77.0);
    let before = estimates.json("/api/encyclopedia/units").await;
    assert_ne!(of(&before, "ostheer_osttruppen_squad")["base"]["hp"], 77.0);
    assert_eq!(before["units"].as_array().unwrap().len(), units.len());

    // Ranks count, on the page and in a fight.
    assert_eq!(of(&index, "soviet_conscripts")["has_ranks"], true);
    let all = retail.json("/api/encyclopedia/units/soviet_conscripts").await;
    let dps = |vet: usize| {
        let stance = &all["stances"][vet * 3 * all["models"].as_u64().unwrap() as usize];
        all["fires"][stance["fire"].as_u64().unwrap() as usize]["infantry"][0].as_f64().unwrap()
    };
    assert!(dps(0) < dps(1) && dps(1) < dps(3), "{} {} {}", dps(0), dps(1), dps(3));
    let hit_rate = async |vet: u8| {
        let report = retail.json(&format!("/api/encyclopedia/duel?{VERSUS}&range=15&vet_a={vet}")).await;
        report["a"]["hits"].as_f64().unwrap() / report["a"]["shots"].as_f64().unwrap()
    };
    let (fresh, skilled) = (hit_rate(0).await, hit_rate(3).await);
    assert!(skilled > fresh, "{skilled} after {fresh}");
}

#[test]
fn a_bad_stats_file_is_an_error() {
    let path = std::env::temp_dir().join(format!("poz2-web-bad-stats-{}.json", std::process::id()));
    assert!(Codex::open(&path).is_err(), "there is none");
    std::fs::write(&path, "{\"format\": \"something else\", \"version\": 1}").unwrap();
    let why = Codex::open(&path).unwrap_err();
    std::fs::remove_file(&path).unwrap();
    assert!(why.contains("something else"), "{why}");
}
