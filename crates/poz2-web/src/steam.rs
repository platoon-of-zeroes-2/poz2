//! Steam sign-in (OpenID 2.0) and the public CoH2 standings and recent matches of a Steam account.
//!
//! The visitor signs in on Steam's own site and comes back with a signed assertion, which
//! Steam confirms when asked directly. No password and no API key is involved. The two
//! outside services sit behind [`SteamVerifier`] and [`RelicClient`], so tests stay offline.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::https;
use crate::ladder::shown_map;

/// Where visitors sign in, and where assertions are checked. Never taken from a request.
pub const OPENID_ENDPOINT: &str = "https://steamcommunity.com/openid/login";
const CLAIMED_ID: &str = "https://steamcommunity.com/openid/id/";
const OPENID_NS: &str = "http://specs.openid.net/auth/2.0";
const IDENTIFIER_SELECT: &str = "http://specs.openid.net/auth/2.0/identifier_select";
/// What the signature must cover for the assertion to mean anything.
const MUST_BE_SIGNED: [&str; 5] = ["op_endpoint", "claimed_id", "identity", "return_to", "response_nonce"];

const RELIC_API: &str = "https://coh2-api.reliclink.com/community/leaderboard";
/// Automatch modes against people, in the order Relic numbers them.
const MODES: [&str; 4] = ["1v1", "2v2", "3v3", "4v4"];
/// The armies by Relic's race number, each with its place in a list of boards.
const RACES: [(&str, u8); 5] = [("Wehrmacht", 1), ("Soviet", 0), ("OKW", 3), ("USF", 2), ("British", 4)];
/// Most CoH2 matches kept per player.
pub const MAX_COH2_MATCHES: usize = 30;

const STEAM_TIMEOUT: Duration = Duration::from_secs(10);
const RELIC_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_ANSWER_BYTES: u64 = 2 * 1024 * 1024;
/// A match history names every player's equipment, so it runs to about 1 MB.
const MAX_HISTORY_BYTES: u64 = 8 * 1024 * 1024;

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

/// Looks up public CoH2 standings and matches. Called on a thread that may block.
pub trait RelicClient: Send + Sync {
    /// `None` when Relic has no such player.
    fn standings(&self, steam_id: &str) -> Result<Option<Standings>, String>;

    /// The latest matches of the player with this [`Standings::profile_id`], newest first.
    fn recent_matches(&self, profile_id: u64) -> Result<Vec<Coh2Match>, String>;
}

/// What Relic's public ladder says about a Steam account.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Standings {
    /// The Steam persona name.
    pub alias: Option<String>,
    pub country: Option<String>,
    /// Best automatch rank, 1 to 20.
    pub rank: Option<u8>,
    /// Relic's number for the player, which its match history goes by.
    pub profile_id: Option<u64>,
    /// The automatch boards with games on them, 1v1 first.
    pub boards: Vec<Coh2Board>,
}

/// A player's record with one army in one CoH2 automatch queue.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Coh2Board {
    /// `1v1`, `2v2`, `3v3` or `4v4`.
    pub mode: String,
    /// `Soviet`, `Wehrmacht`, `USF`, `OKW` or `British`.
    pub army: String,
    /// Rank 1 to 20, while ranked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rank: Option<u8>,
    /// The best rank ever held, 1 to 20: Relic drops the current one of whoever stops playing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub best_rank: Option<u8>,
    /// Place on the board, 1 at the top, while ranked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub leaderboard_rank: Option<u32>,
    pub wins: u32,
    pub losses: u32,
    /// Wins in a row, or losses when negative.
    pub streak: i32,
    pub drops: u32,
    pub disputes: u32,
}

/// One finished CoH2 match, from the player's side.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Coh2Match {
    pub match_id: u64,
    pub started_epoch_secs: u64,
    pub finished_epoch_secs: u64,
    pub map_name: String,
    /// `1v1` to `4v4` for automatch, `AI` for automatch against the AI, else `Custom`.
    pub mode: String,
    pub army: String,
    pub won: bool,
    pub duration_secs: u32,
    /// Always `coh2`, to tell it from a POZ2 match.
    pub source: String,
}

impl Default for Coh2Match {
    fn default() -> Self {
        Self {
            match_id: 0,
            started_epoch_secs: 0,
            finished_epoch_secs: 0,
            map_name: String::new(),
            mode: String::new(),
            army: String::new(),
            won: false,
            duration_secs: 0,
            source: "coh2".into(),
        }
    }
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
    #[serde(default)]
    profile_id: u64,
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
    /// Place on the board, -1 when not ranked now.
    #[serde(default)]
    rank: i64,
    #[serde(default)]
    wins: i64,
    #[serde(default)]
    losses: i64,
    #[serde(default)]
    streak: i64,
    #[serde(default)]
    drops: i64,
    #[serde(default)]
    disputes: i64,
}

impl BoardStat {
    /// Mode and race of a single player's automatch board. The other boards are custom games,
    /// arranged teams and AI games.
    fn automatch(&self) -> Option<(usize, usize)> {
        match self.leaderboard_id {
            // Four modes of the first four armies; the British came later.
            id @ 4..=19 => Some(((id as usize - 4) / 4, (id as usize - 4) % 4)),
            id @ 51..=54 => Some((id as usize - 51, 4)),
            _ => None,
        }
    }
}

/// A rank level, if it is one.
fn level(level: i64) -> Option<u8> {
    u8::try_from(level).ok().filter(|l| (1..=20).contains(l))
}

fn count(n: i64) -> u32 {
    u32::try_from(n.max(0)).unwrap_or(u32::MAX)
}

/// Read a `GetPersonalStat` answer. The rank is the best one held now, else the best one ever
/// held.
pub fn parse_standings(bytes: &[u8], steam_id: &str) -> Result<Option<Standings>, String> {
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
    let own_boards = stat.boards.iter().filter(|b| b.statgroup_id == group.id);
    let mut automatch: Vec<_> = own_boards.filter_map(|b| Some((b.automatch()?, b))).collect();
    automatch.sort_by_key(|((mode, race), _)| (*mode, RACES[*race].1));
    let ranked = |of: fn(&BoardStat) -> i64| automatch.iter().filter_map(|(_, b)| level(of(b))).max();
    let boards = automatch.iter().filter(|(_, b)| b.wins > 0 || b.losses > 0).map(|((mode, race), b)| Coh2Board {
        mode: MODES[*mode].into(),
        army: RACES[*race].0.into(),
        rank: level(b.ranklevel),
        best_rank: level(b.highestranklevel.max(b.ranklevel)),
        leaderboard_rank: u32::try_from(b.rank).ok().filter(|rank| *rank > 0),
        wins: count(b.wins),
        losses: count(b.losses),
        streak: b.streak.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
        drops: count(b.drops),
        disputes: count(b.disputes),
    });
    Ok(Some(Standings {
        alias: member.alias.clone(),
        country: member.country.clone(),
        rank: ranked(|b| b.ranklevel).or_else(|| ranked(|b| b.highestranklevel)),
        profile_id: Some(member.profile_id).filter(|id| *id > 0),
        boards: boards.collect(),
    }))
}

#[derive(Deserialize)]
struct MatchHistory {
    result: RelicResult,
    #[serde(default, rename = "matchHistoryStats")]
    matches: Vec<PlayedMatch>,
}

#[derive(Deserialize)]
struct PlayedMatch {
    id: u64,
    #[serde(default)]
    mapname: String,
    #[serde(default)]
    matchtype_id: i64,
    #[serde(default)]
    startgametime: i64,
    #[serde(default)]
    completiontime: i64,
    #[serde(default, rename = "matchhistoryreportresults")]
    results: Vec<PlayerResult>,
}

#[derive(Deserialize)]
struct PlayerResult {
    profile_id: u64,
    /// 1 for a win, 0 for a loss.
    resulttype: i64,
    race_id: usize,
}

/// Relic's match types: 1 to 4 are automatch, 5 to 16 automatch against the AI, 0 and 22
/// custom games.
fn mode_of(matchtype_id: i64) -> &'static str {
    match matchtype_id {
        1..=4 => MODES[matchtype_id as usize - 1],
        5..=16 => "AI",
        _ => "Custom",
    }
}

/// Read a match history answer: the finished matches `profile_id` played, newest first, at
/// most [`MAX_COH2_MATCHES`]. Relic groups them by queue, so the order here is by time.
pub fn parse_recent_matches(bytes: &[u8], profile_id: u64) -> Result<Vec<Coh2Match>, String> {
    let history: MatchHistory = serde_json::from_slice(bytes).map_err(|e| format!("unexpected answer ({e})"))?;
    if history.result.message != "SUCCESS" {
        return Err("Relic refused the request".into());
    }
    let played = history.matches.iter().filter_map(|m| {
        let own = m.results.iter().find(|r| r.profile_id == profile_id)?;
        let won = match own.resulttype {
            1 => true,
            0 => false,
            _ => return None,
        };
        let started = u64::try_from(m.startgametime).ok().filter(|t| *t > 0)?;
        let finished = u64::try_from(m.completiontime).ok().filter(|t| *t >= started)?;
        let map = shown_map(&m.mapname);
        Some(Coh2Match {
            match_id: m.id,
            started_epoch_secs: started,
            finished_epoch_secs: finished,
            map_name: if map.is_empty() { "Unknown map".into() } else { map },
            mode: mode_of(m.matchtype_id).into(),
            army: RACES.get(own.race_id).map_or("Unknown", |(name, _)| name).into(),
            won,
            duration_secs: u32::try_from(finished - started).unwrap_or(u32::MAX),
            ..Coh2Match::default()
        })
    });
    let mut played: Vec<Coh2Match> = played.collect();
    played.sort_by_key(|m| std::cmp::Reverse((m.finished_epoch_secs, m.match_id)));
    played.dedup_by_key(|m| m.match_id);
    played.truncate(MAX_COH2_MATCHES);
    Ok(played)
}

/// The real Steam and Relic services.
pub struct Online;

impl SteamVerifier for Online {
    fn check_authentication(&self, params: &[(String, String)]) -> Result<bool, String> {
        let form = params.iter().map(|(k, v)| (k.as_str(), v.as_str()));
        let res = https::agent(STEAM_TIMEOUT)?.post(OPENID_ENDPOINT).send_form(form).map_err(|e| e.to_string())?;
        Ok(says_valid(&String::from_utf8_lossy(&https::body(res, MAX_ANSWER_BYTES)?)))
    }
}

impl RelicClient for Online {
    fn standings(&self, steam_id: &str) -> Result<Option<Standings>, String> {
        let names = encode(&format!("[\"/steam/{steam_id}\"]"));
        let url = format!("{RELIC_API}/GetPersonalStat?title=coh2&profile_names={names}");
        let res = https::agent(RELIC_TIMEOUT)?.get(url).call().map_err(|e| e.to_string())?;
        parse_standings(&https::body(res, MAX_ANSWER_BYTES)?, steam_id)
    }

    fn recent_matches(&self, profile_id: u64) -> Result<Vec<Coh2Match>, String> {
        // Relic has switched off plain `getRecentMatchHistory` ("ENDPOINT_IS_DEPRECATED").
        let url = format!("{RELIC_API}/getRecentMatchHistoryByProfileId?title=coh2&profile_id={profile_id}");
        let res = https::agent(RELIC_TIMEOUT)?.get(url).call().map_err(|e| e.to_string())?;
        parse_recent_matches(&https::body(res, MAX_HISTORY_BYTES)?, profile_id)
    }
}

/// A sign-in that has gone to Steam and not come back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    /// The key to link; `None` for somebody who only wants to see their computers.
    pub pubkey_hex: Option<String>,
    pub name: Option<String>,
    /// Go by the Steam name rather than by `name`.
    pub use_steam_name: bool,
    /// The game signed the link that led here with the key's secret half.
    pub key_proven: bool,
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

/// Leave to change one Steam account's list of computers, given to the page that Steam has just sent
/// somebody back to. The page sends it along with what it asks for; it is good once, for
/// [`PASS_TTL`]. Nobody else can know it, so a form on another site cannot use it either.
#[derive(Default)]
pub struct DevicePasses(Mutex<HashMap<String, (Instant, String)>>);

/// How long the page with the computers can be used.
pub const PASS_TTL: Duration = Duration::from_secs(15 * 60);

impl DevicePasses {
    /// `None` when too many are out.
    pub fn issue(&self, steam_id: &str, now: Instant) -> Result<Option<String>, String> {
        let pass = new_state()?;
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        // One page per account: an older one that is still open somewhere is of no use any more.
        map.retain(|_, (since, owner)| now.duration_since(*since) < PASS_TTL && owner != steam_id);
        if map.len() >= MAX_PENDING {
            return Ok(None);
        }
        map.insert(pass.clone(), (now, steam_id.to_string()));
        Ok(Some(pass))
    }

    /// The Steam account the pass is for.
    pub fn take(&self, pass: &str, now: Instant) -> Option<String> {
        let (since, steam_id) = self.0.lock().unwrap_or_else(|e| e.into_inner()).remove(pass)?;
        (now.duration_since(since) < PASS_TTL).then_some(steam_id)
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
    fn a_pass_is_good_once_for_a_while_and_for_its_account() {
        let (passes, now) = (DevicePasses::default(), Instant::now());
        let first = passes.issue("ann", now).unwrap().unwrap();
        let second = passes.issue("ann", now).unwrap().unwrap();
        let bo = passes.issue("bo", now).unwrap().unwrap();
        assert_eq!((passes.take(&first, now), passes.take("", now)), (None, None), "a newer page replaces it");
        assert_eq!((passes.take(&second, now).as_deref(), passes.take(&second, now)), (Some("ann"), None));
        assert_eq!(passes.take(&bo, now + PASS_TTL), None);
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
        let pending = Pending { pubkey_hex: Some("k".into()), name: None, use_steam_name: false, key_proven: false, return_to: BACK.into() };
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
        assert_eq!(ann, Standings { alias: Some("Ann".into()), country: Some("us".into()), ..Standings::default() });
        assert_eq!(parse_standings(answer(vec![]).as_bytes(), "76561198000000009"), Ok(None));
        let unknown = br#"{"result":{"code":3, "message":"UNREGISTERED_PROFILE_NAME"}}"#;
        assert_eq!(parse_standings(unknown, ID), Ok(None));
        assert!(parse_standings(b"<html>", ID).is_err());
        assert!(parse_standings(br#"{"result":{"code":9,"message":"DOWN"}}"#, ID).is_err());
    }
    #[test]
    fn relics_answer_gives_every_automatch_board_with_games() {
        let stat = include_bytes!("../tests/data/relic_personal_stat.json");
        let ann = parse_standings(stat, ID).unwrap().unwrap();
        assert_eq!((ann.profile_id, ann.rank), (Some(1001), Some(14)));
        let boards: Vec<(&str, &str)> = ann.boards.iter().map(|b| (b.mode.as_str(), b.army.as_str())).collect();
        // Not the empty board, the arranged team's, the custom games' or the AI's.
        assert_eq!(boards, [("1v1", "Soviet"), ("1v1", "Wehrmacht"), ("2v2", "USF"), ("2v2", "British"), ("4v4", "OKW")]);
        assert_eq!(
            ann.boards[1],
            Coh2Board {
                mode: "1v1".into(),
                army: "Wehrmacht".into(),
                rank: Some(14),
                best_rank: Some(15),
                leaderboard_rank: Some(212),
                wins: 60,
                losses: 40,
                streak: 3,
                drops: 2,
                disputes: 1,
            }
        );
        let unranked = &ann.boards[0];
        assert_eq!((unranked.rank, unranked.best_rank, unranked.leaderboard_rank, unranked.streak), (None, Some(9), None, -2));
        // Every board number Relic has for one player's automatch.
        let named = |leaderboard_id| {
            let stat: BoardStat = serde_json::from_value(serde_json::json!({ "statgroup_id": 1, "leaderboard_id": leaderboard_id })).unwrap();
            stat.automatch().map(|(mode, race)| format!("{} {}", MODES[mode], RACES[race].0))
        };
        for (id, name) in [(4, "1v1 Wehrmacht"), (7, "1v1 USF"), (10, "2v2 OKW"), (13, "3v3 Soviet"), (19, "4v4 USF"), (51, "1v1 British"), (54, "4v4 British")] {
            assert_eq!(named(id).as_deref(), Some(name), "{id}");
        }
        for id in [0, 3, 20, 25, 30, 50, 55] {
            assert_eq!(named(id), None, "{id}");
        }
    }

    #[test]
    fn relics_history_gives_the_latest_matches_from_the_players_side() {
        let history = include_bytes!("../tests/data/relic_match_history.json");
        let played = parse_recent_matches(history, 1001).unwrap();
        // Neither the one still running nor the one the player was not in.
        let ids: Vec<u64> = played.iter().map(|m| m.match_id).collect();
        assert_eq!(ids, [9005, 9001, 9003, 9002], "newest first");
        assert_eq!(
            played[1],
            Coh2Match {
                match_id: 9001,
                started_epoch_secs: 1_794_978_862,
                finished_epoch_secs: 1_794_979_206,
                map_name: "Crossing In The Woods".into(),
                mode: "1v1".into(),
                army: "Wehrmacht".into(),
                won: true,
                duration_secs: 344,
                source: "coh2".into(),
            }
        );
        let rest: Vec<_> = played.iter().map(|m| (m.mode.as_str(), m.army.as_str(), m.map_name.as_str(), m.won)).collect();
        assert_eq!(rest[0], ("Custom", "British", "Langres", false));
        assert_eq!(rest[2], ("AI", "USF", "Unknown map", true));
        assert_eq!(rest[3], ("2v2", "Soviet", "Einhoven Country", false));
        // The other player of 9001 sees it the other way round.
        let theirs = parse_recent_matches(history, 1002).unwrap();
        assert!(theirs.iter().any(|m| m.match_id == 9001 && !m.won && m.army == "Soviet"));

        let empty = br#"{"result":{"code":0,"message":"SUCCESS"},"matchHistoryStats":[],"profiles":[]}"#;
        assert_eq!(parse_recent_matches(empty, 1001), Ok(vec![]));
        assert!(parse_recent_matches(br#"{"result":{"code":12, "message":"ENDPOINT_IS_DEPRECATED"}}"#, 1001).is_err());
        assert!(parse_recent_matches(b"<html>", 1001).is_err());
    }

    #[test]
    fn a_long_history_keeps_only_the_newest() {
        let matches: Vec<_> = (1..=80)
            .map(|n| {
                serde_json::json!({
                    "id": n, "mapname": "2p_x", "matchtype_id": 1, "startgametime": 1000 + n * 10, "completiontime": 1005 + n * 10,
                    "matchhistoryreportresults": [{ "profile_id": 1, "resulttype": 1, "race_id": 1 }],
                })
            })
            .collect();
        let history = serde_json::json!({ "result": { "code": 0, "message": "SUCCESS" }, "matchHistoryStats": matches });
        let played = parse_recent_matches(history.to_string().as_bytes(), 1).unwrap();
        assert_eq!((played.len(), played[0].match_id, played[29].match_id), (MAX_COH2_MATCHES, 80, 51));
    }
}
