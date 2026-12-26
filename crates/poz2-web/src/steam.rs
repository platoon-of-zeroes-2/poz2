//! Steam sign-in (OpenID 2.0) and the public CoH2 standings of a Steam account.
//!
//! The visitor signs in on Steam's own site and comes back with a signed assertion, which
//! Steam confirms when asked directly. No password and no API key is involved. The two
//! outside services sit behind [`SteamVerifier`] and [`RelicClient`], so tests stay offline.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;

/// Where visitors sign in, and where assertions are checked. Never taken from a request.
pub const OPENID_ENDPOINT: &str = "https://steamcommunity.com/openid/login";
const CLAIMED_ID: &str = "https://steamcommunity.com/openid/id/";
const OPENID_NS: &str = "http://specs.openid.net/auth/2.0";
const IDENTIFIER_SELECT: &str = "http://specs.openid.net/auth/2.0/identifier_select";
/// What the signature must cover for the assertion to mean anything.
const MUST_BE_SIGNED: [&str; 5] = ["op_endpoint", "claimed_id", "identity", "return_to", "response_nonce"];

const RELIC_API: &str = "https://coh2-api.reliclink.com/community/leaderboard/GetPersonalStat";
/// Automatch boards of a single player: 1v1 to 4v4 of each army. The others are custom
/// games, arranged teams and AI games.
const AUTOMATCH_BOARDS: [std::ops::RangeInclusive<u32>; 2] = [4..=19, 51..=54];

const STEAM_TIMEOUT: Duration = Duration::from_secs(10);
const RELIC_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_ANSWER_BYTES: u64 = 2 * 1024 * 1024;

/// How long a visitor may take to sign in.
pub const STATE_TTL: Duration = Duration::from_secs(10 * 60);
/// Most sign-ins under way at once.
pub const MAX_PENDING: usize = 4096;

/// Query or form fields in the order they came.
pub type Pairs = Vec<(String, String)>;

/// Asks Steam about an assertion. Called on a thread that may block.
pub trait SteamVerifier: Send + Sync {
    /// Whether Steam confirms `params` (an OpenID `check_authentication` request). An error
    /// means Steam could not be asked.
    fn check_authentication(&self, params: &[(String, String)]) -> Result<bool, String>;
}

/// Looks up public CoH2 standings. Called on a thread that may block.
pub trait RelicClient: Send + Sync {
    /// `None` when Relic has no such player.
    fn standings(&self, steam_id: &str) -> Result<Option<Standings>, String>;
}

/// What Relic's public ladder says about a Steam account.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Standings {
    /// The Steam persona name.
    pub alias: Option<String>,
    pub country: Option<String>,
    /// Best automatch rank, 1 to 20.
    pub rank: Option<u8>,
}

/// `text` percent-encoded for a query.
pub fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Where Steam sends the visitor back to.
pub fn return_to(origin: &str, state: &str) -> String {
    format!("{origin}/auth/steam/callback?state={state}")
}

/// The address on Steam that starts a sign-in for the site at `origin`.
pub fn sign_in_url(origin: &str, return_to: &str) -> String {
    let realm = format!("{origin}/");
    let query = [
        ("openid.ns", OPENID_NS),
        ("openid.mode", "checkid_setup"),
        ("openid.return_to", return_to),
        ("openid.realm", &realm),
        ("openid.identity", IDENTIFIER_SELECT),
        ("openid.claimed_id", IDENTIFIER_SELECT),
    ];
    let query: Vec<String> = query.iter().map(|(k, v)| format!("{k}={}", encode(v))).collect();
    format!("{OPENID_ENDPOINT}?{}", query.join("&"))
}

/// The only value of `name`: a field given twice counts as missing.
pub fn single<'a>(params: &'a [(String, String)], name: &str) -> Option<&'a str> {
    let mut values = params.iter().filter(|(k, _)| k == name).map(|(_, v)| v.as_str());
    let value = values.next()?;
    values.next().is_none().then_some(value)
}

/// The Steam account an assertion claims, once everything but Steam's own word is checked:
/// it is for this very sign-in (`return_to`), from Steam, and signed where it matters.
pub fn claimed_steam_id(params: &[(String, String)], return_to: &str) -> Option<String> {
    let field = |name: &str| single(params, &format!("openid.{name}"));
    let expected = [("ns", OPENID_NS), ("mode", "id_res"), ("op_endpoint", OPENID_ENDPOINT), ("return_to", return_to)];
    if expected.iter().any(|(name, value)| field(name) != Some(value)) {
        return None;
    }
    let signed: Vec<&str> = field("signed")?.split(',').collect();
    if MUST_BE_SIGNED.iter().any(|name| !signed.contains(name)) || field("sig")?.is_empty() {
        return None;
    }
    let claimed = field("claimed_id")?;
    if field("identity") != Some(claimed) {
        return None;
    }
    let id = claimed.strip_prefix(CLAIMED_ID)?;
    (id.len() == 17 && id.bytes().all(|b| b.is_ascii_digit())).then(|| id.to_string())
}

/// The question to Steam: the assertion as it came, with the mode changed.
pub fn check_request(params: &[(String, String)]) -> Pairs {
    let openid = params.iter().filter(|(k, _)| k.starts_with("openid."));
    openid
        .map(|(k, v)| (k.clone(), if k == "openid.mode" { "check_authentication".into() } else { v.clone() }))
        .collect()
}

/// Steam's answer is `key:value` lines.
fn says_valid(answer: &str) -> bool {
    answer.lines().any(|line| line.trim_end() == "is_valid:true")
}

#[derive(Deserialize)]
struct PersonalStat {
    result: RelicResult,
    #[serde(default, rename = "statGroups")]
    groups: Vec<StatGroup>,
    #[serde(default, rename = "leaderboardStats")]
    boards: Vec<BoardStat>,
}

#[derive(Deserialize)]
struct RelicResult {
    message: String,
}

#[derive(Deserialize)]
struct StatGroup {
    id: i64,
    #[serde(rename = "type")]
    size: i64,
    #[serde(default)]
    members: Vec<Member>,
}

#[derive(Deserialize)]
struct Member {
    name: String,
    alias: Option<String>,
    country: Option<String>,
}

#[derive(Deserialize)]
struct BoardStat {
    statgroup_id: i64,
    leaderboard_id: u32,
    /// Below 1 when the player is not ranked now.
    #[serde(default)]
    ranklevel: i64,
    #[serde(default)]
    highestranklevel: i64,
}

/// Read Relic's answer. The rank is the best one held now, else the best one ever held.
fn parse_standings(bytes: &[u8], steam_id: &str) -> Result<Option<Standings>, String> {
    let stat: PersonalStat = serde_json::from_slice(bytes).map_err(|e| format!("unexpected answer ({e})"))?;
    match stat.result.message.as_str() {
        "SUCCESS" => {}
        "UNREGISTERED_PROFILE_NAME" => return Ok(None),
        _ => return Err("Relic refused the request".into()),
    }
    let profile = format!("/steam/{steam_id}");
    let own = stat.groups.iter().filter(|g| g.size == 1);
    let Some((group, member)) = own.flat_map(|g| g.members.iter().map(move |m| (g, m))).find(|(_, m)| m.name == profile) else {
        return Ok(None);
    };
    let ranked = |level: fn(&BoardStat) -> i64| {
        let boards = stat.boards.iter().filter(|b| b.statgroup_id == group.id);
        let automatch = boards.filter(|b| AUTOMATCH_BOARDS.iter().any(|ids| ids.contains(&b.leaderboard_id)));
        automatch.map(level).filter(|level| (1..=20).contains(level)).max()
    };
    let rank = ranked(|b| b.ranklevel).or_else(|| ranked(|b| b.highestranklevel));
    Ok(Some(Standings { alias: member.alias.clone(), country: member.country.clone(), rank: rank.map(|r| r as u8) }))
}

/// Whether this CPU has what graviola, the TLS crypto, needs; it panics otherwise.
pub fn tls_cpu_supported() -> bool {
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

fn agent(timeout: Duration) -> Result<ureq::Agent, String> {
    if !tls_cpu_supported() {
        return Err("this CPU lacks the AES/AVX2 features HTTPS needs".into());
    }
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .root_certs(ureq::tls::RootCerts::WebPki)
        .unversioned_rustls_crypto_provider(Arc::new(rustls_graviola::default_provider()))
        .build();
    Ok(ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        .max_redirects(0)
        .timeout_global(Some(timeout))
        .user_agent(format!("poz2-web/{}", poz2_version::wire_version()))
        .build()
        .new_agent())
}

fn body(mut res: ureq::http::Response<ureq::Body>) -> Result<Vec<u8>, String> {
    res.body_mut().with_config().limit(MAX_ANSWER_BYTES).read_to_vec().map_err(|e| e.to_string())
}

/// The real Steam and Relic services.
pub struct Online;

impl SteamVerifier for Online {
    fn check_authentication(&self, params: &[(String, String)]) -> Result<bool, String> {
        let form = params.iter().map(|(k, v)| (k.as_str(), v.as_str()));
        let res = agent(STEAM_TIMEOUT)?.post(OPENID_ENDPOINT).send_form(form).map_err(|e| e.to_string())?;
        Ok(says_valid(&String::from_utf8_lossy(&body(res)?)))
    }
}

impl RelicClient for Online {
    fn standings(&self, steam_id: &str) -> Result<Option<Standings>, String> {
        let names = encode(&format!("[\"/steam/{steam_id}\"]"));
        let url = format!("{RELIC_API}?title=coh2&profile_names={names}");
        let res = agent(RELIC_TIMEOUT)?.get(url).call().map_err(|e| e.to_string())?;
        parse_standings(&body(res)?, steam_id)
    }
}

/// A sign-in that has gone to Steam and not come back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub pubkey_hex: String,
    pub name: Option<String>,
    pub return_to: String,
}

/// The sign-ins under way, by their secret state token. Each token works once.
#[derive(Default)]
pub struct PendingSignIns(Mutex<HashMap<String, (Instant, Pending)>>);

impl PendingSignIns {
    /// False when too many sign-ins are under way.
    pub fn insert(&self, state: String, pending: Pending, now: Instant) -> bool {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() >= MAX_PENDING {
            map.retain(|_, (since, _)| now.duration_since(*since) < STATE_TTL);
        }
        let room = map.len() < MAX_PENDING;
        if room {
            map.insert(state, (now, pending));
        }
        room
    }

    pub fn take(&self, state: &str, now: Instant) -> Option<Pending> {
        let (since, pending) = self.0.lock().unwrap_or_else(|e| e.into_inner()).remove(state)?;
        (now.duration_since(since) < STATE_TTL).then_some(pending)
    }
}

/// 32 random bytes as hex.
pub fn new_state() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes).map_err(|e| format!("no randomness ({e})"))?;
    Ok(poz2_version::release::hex(&bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "76561198000000001";
    const BACK: &str = "https://poz2.example/auth/steam/callback?state=ab";

    fn assertion() -> Pairs {
        let claimed = format!("{CLAIMED_ID}{ID}");
        [
            ("state", "ab"),
            ("openid.ns", OPENID_NS),
            ("openid.mode", "id_res"),
            ("openid.op_endpoint", OPENID_ENDPOINT),
            ("openid.claimed_id", &claimed),
            ("openid.identity", &claimed),
            ("openid.return_to", BACK),
            ("openid.response_nonce", "2026-12-26T00:00:00Zx"),
            ("openid.assoc_handle", "1234567890"),
            ("openid.signed", "signed,op_endpoint,claimed_id,identity,return_to,response_nonce,assoc_handle"),
            ("openid.sig", "c2ln"),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .to_vec()
    }

    #[test]
    fn only_a_whole_assertion_for_this_sign_in_names_an_account() {
        assert_eq!(claimed_steam_id(&assertion(), BACK).as_deref(), Some(ID));
        assert_eq!(claimed_steam_id(&assertion(), "https://poz2.example/auth/steam/callback?state=cd"), None);
        for (field, value) in [
            ("openid.mode", "cancel"),
            ("openid.op_endpoint", "https://evil.example/openid/login"),
            ("openid.claimed_id", "https://steamcommunity.com/openid/id/76561198000000002"),
            ("openid.identity", "https://steamcommunity.com/openid/id/76561198000000002"),
            ("openid.signed", "signed,op_endpoint,return_to,response_nonce"),
            ("openid.sig", ""),
        ] {
            let mut bad = assertion();
            bad.iter_mut().find(|(k, _)| k == field).unwrap().1 = value.into();
            assert_eq!(claimed_steam_id(&bad, BACK), None, "{field}");
            let mut missing = assertion();
            missing.retain(|(k, _)| k != field);
            assert_eq!(claimed_steam_id(&missing, BACK), None, "no {field}");
            let mut twice = assertion();
            twice.push((field.into(), value.into()));
            assert_eq!(claimed_steam_id(&twice, BACK), None, "two of {field}");
        }
        for id in ["7656119800000000", "765611980000000011", "7656119800000000x", "../76561198000000001", ""] {
            let mut bad = assertion();
            for (k, v) in &mut bad {
                if k == "openid.claimed_id" || k == "openid.identity" {
                    *v = format!("{CLAIMED_ID}{id}");
                }
            }
            assert_eq!(claimed_steam_id(&bad, BACK), None, "{id}");
        }
    }

    #[test]
    fn steam_is_asked_about_exactly_what_came() {
        let asked = check_request(&assertion());
        assert_eq!(single(&asked, "openid.mode"), Some("check_authentication"));
        assert_eq!(single(&asked, "openid.sig"), Some("c2ln"));
        assert_eq!(asked.len(), assertion().len() - 1, "our own state stays here");
        assert!(says_valid("ns:http://specs.openid.net/auth/2.0\nis_valid:true\n"));
        for no in ["", "is_valid:false\n", "x_is_valid:true", "is_valid:true!", "<html>is_valid:true</html>"] {
            assert!(!says_valid(no), "{no}");
        }
    }

    #[test]
    fn the_sign_in_address_is_encoded() {
        let url = sign_in_url("https://poz2.example", BACK);
        assert!(url.starts_with("https://steamcommunity.com/openid/login?openid.ns=http%3A%2F%2Fspecs.openid.net%2Fauth%2F2.0&"));
        assert!(url.contains("openid.return_to=https%3A%2F%2Fpoz2.example%2Fauth%2Fsteam%2Fcallback%3Fstate%3Dab&"));
        assert!(url.contains("openid.realm=https%3A%2F%2Fpoz2.example%2F&"));
        assert_eq!(encode("é &"), "%C3%A9%20%26");
    }

    #[test]
    fn states_work_once_expire_and_are_bounded() {
        let pending = Pending { pubkey_hex: "k".into(), name: None, return_to: BACK.into() };
        let all = PendingSignIns::default();
        let t0 = Instant::now();
        assert!(all.insert("a".into(), pending.clone(), t0));
        assert_eq!(all.take("a", t0), Some(pending.clone()));
        assert_eq!(all.take("a", t0), None, "used up");
        assert!(all.insert("b".into(), pending.clone(), t0));
        assert_eq!(all.take("b", t0 + STATE_TTL), None, "too late");
        for n in 0..MAX_PENDING {
            assert!(all.insert(n.to_string(), pending.clone(), t0));
        }
        assert!(!all.insert("full".into(), pending.clone(), t0));
        assert!(all.insert("later".into(), pending, t0 + STATE_TTL), "expired ones make room");
        let (a, b) = (new_state().unwrap(), new_state().unwrap());
        assert!(a.len() == 64 && a != b);
    }

    #[test]
    fn relics_answer_gives_the_best_automatch_rank() {
        let board = |group: i64, id: u32, now: i64, best: i64| {
            serde_json::json!({ "statgroup_id": group, "leaderboard_id": id, "wins": 9, "rank": 3, "ranklevel": now, "highestranklevel": best })
        };
        let answer = |boards: Vec<serde_json::Value>| {
            serde_json::json!({
                "result": { "code": 0, "message": "SUCCESS" },
                "statGroups": [
                    { "id": 2, "type": 2, "members": [{ "name": "/steam/76561198000000002", "alias": "Bo", "country": "de" }] },
                    { "id": 1, "name": "", "type": 1, "members": [{ "name": format!("/steam/{ID}"), "alias": "Ann", "country": "us" }] },
                ],
                "leaderboardStats": boards,
            })
            .to_string()
        };
        let rank = |boards| parse_standings(answer(boards).as_bytes(), ID).unwrap().unwrap().rank;
        // The arranged team (group 2), custom (1) and AI (30) boards do not count.
        let all = vec![board(1, 4, 12, 15), board(1, 51, 14, 14), board(1, 5, -1, 19), board(2, 20, 20, 20), board(1, 1, 18, 18), board(1, 30, 17, 17)];
        assert_eq!(rank(all), Some(14));
        assert_eq!(rank(vec![board(1, 4, -1, 11), board(1, 5, 0, 9)]), Some(11), "not ranked now");
        assert_eq!(rank(vec![board(1, 4, -1, 0)]), None);
        let ann = parse_standings(answer(vec![]).as_bytes(), ID).unwrap().unwrap();
        assert_eq!(ann, Standings { alias: Some("Ann".into()), country: Some("us".into()), rank: None });
        assert_eq!(parse_standings(answer(vec![]).as_bytes(), "76561198000000009"), Ok(None));
        let unknown = br#"{"result":{"code":3, "message":"UNREGISTERED_PROFILE_NAME"}}"#;
        assert_eq!(parse_standings(unknown, ID), Ok(None));
        assert!(parse_standings(b"<html>", ID).is_err());
        assert!(parse_standings(br#"{"result":{"code":9,"message":"DOWN"}}"#, ID).is_err());
    }
}
