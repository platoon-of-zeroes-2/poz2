//! Milestone 65: the in-game "Report Bug" button.
//!
//! The pause menu and the Main Menu & Lobby each have a Report Bug button that opens a
//! bug-report page in the default browser, with what the game knows filled in:
//!
//! 1. **A configured portal.** `update.json`'s `bug_report_url`, else the token update
//!    server's own site (the friends' private portal, `poz2-web`): its form with the Game
//!    build (and, from a match, Map and Army) filled in:
//!    `https://bugs.example/?build=0.65.0-abc1234&map=Langres&army=Soviet`
//! 2. **Otherwise the project's own site**, whose form needs no account, with the same fields:
//!    `https://poz2.org/bugs?build=0.65.0-abc1234&map=Langres&army=Soviet`
//! 3. **GitHub Issues of a fork**, when `update.json` names a repository that is not this
//!    build's own: a pre-filled *New issue* page whose title and body carry the version,
//!    commit, OS, map, faction and a short bug template:
//!    `https://github.com/<repo>/issues/new?labels=bug&title=…&body=…`
//!
//! Only those fields go out: never a player name, a path, a host name, an address or a
//! token (the tests check it).
//!
//! The browser is started with the platform's own opener and no extra crate:
//! `xdg-open` on Linux and the BSDs, `open` on macOS, `cmd /C start "" "<url>"` on Windows.

use crate::ui_button::Interaction;
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

use bevy::prelude::*;
use poz2_sim::Faction;

/// The Army choice of the site's report form for `faction` (the `<select name="army">`
/// options in `poz2-web/src/assets/index.html`, which the server also validates against).
pub fn web_army_label(faction: Faction) -> &'static str {
    match faction {
        Faction::Soviet => "Soviet",
        Faction::Wehrmacht => "Wehrmacht",
        Faction::UsForces => "USF",
        Faction::Okw => "OKW",
        Faction::British => "British",
    }
}

/// Encode one query-string value the way an HTML form does
/// (`application/x-www-form-urlencoded`): letters, digits and `-._~` stay, a space becomes
/// `+`, every other byte of the UTF-8 text becomes `%XX`.
pub fn encode_query_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(char::from(byte));
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Percent-encode every byte but letters, digits and `-._~` (RFC 3986 unreserved): a
/// space is `%20`, a newline `%0A`. GitHub's pre-filled issue fields read this exactly.
pub fn encode_uri_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len() * 3);
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(char::from(byte));
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// The bug-report link of the portal `site` for `build` (`0.65.0-abc1234`), with the
/// current `map` and the local `army` when the report comes from a match. Blank values
/// are left out.
pub fn bug_report_url(site: &str, build: &str, map: Option<&str>, army: Option<&str>) -> String {
    let sep = if site.contains('?') { '&' } else { '?' };
    let mut url = format!("{site}{sep}build={}", encode_query_value(build.trim()));
    for (key, value) in [("map", map), ("army", army)] {
        if let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) {
            url.push('&');
            url.push_str(key);
            url.push('=');
            url.push_str(&encode_query_value(value));
        }
    }
    url
}

/// A map name fit for a public report: a path's file stem only (a mod map loaded from a
/// folder never shows where it lives), control characters dropped, at most 64 characters.
pub fn public_map_name(map: &str) -> String {
    let last = map.rsplit(['/', '\\']).next().unwrap_or(map);
    let stem = last.rsplit_once('.').map_or(last, |(stem, _)| stem);
    stem.chars().filter(|c| !c.is_control()).take(64).collect::<String>().trim().to_string()
}

/// What a GitHub issue says about this build and where it happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssueFacts<'a> {
    pub version: &'a str,
    pub commit: &'a str,
    pub os: &'a str,
    pub arch: &'a str,
    pub map: Option<&'a str>,
    pub faction: Option<&'a str>,
}

/// The pre-filled GitHub *New issue* link for `repo`.
pub fn github_issue_url(repo: &str, facts: &IssueFacts<'_>) -> String {
    let map = facts.map.map(public_map_name).filter(|m| !m.is_empty());
    let faction = facts.faction.map(str::trim).filter(|f| !f.is_empty());
    let mut title = format!("[v{}] Bug", facts.version);
    if let Some(map) = &map {
        title.push_str(&format!(" on {map}"));
    }
    if let Some(faction) = faction {
        title.push_str(&format!(" ({faction})"));
    }
    title.push_str(": <short description>");
    let body = format!(
        "**Version:** v{version} ({commit})\n\
         **OS:** {os} {arch}\n\
         **Map:** {map}\n\
         **Faction:** {faction}\n\
         \n\
         ### What happened?\n\
         \n\
         \n\
         ### What did you expect to happen?\n\
         \n\
         \n\
         ### Steps to reproduce\n\
         1. \n\
         2. \n\
         \n\
         ### Screenshots or log\n\
         Attach a screenshot, or `poz2.log` from the {product} data folder after checking it for anything private.\n",
        version = facts.version,
        commit = facts.commit,
        os = facts.os,
        arch = facts.arch,
        map = map.as_deref().unwrap_or("(main menu / lobby)"),
        faction = faction.unwrap_or("(not in a match)"),
        product = poz2_version::PRODUCT_NAME,
    );
    format!(
        "https://github.com/{repo}/issues/new?labels=bug&title={}&body={}",
        encode_uri_component(&title),
        encode_uri_component(&body)
    )
}

/// Where Report Bug goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReportTarget {
    /// A page with the site's report form: a configured one (`bug_report_url`, or the friends'
    /// private update server), else the project's own.
    Site(String),
    /// GitHub Issues of a fork.
    GitHub(String),
}

/// The report form of the project's own site.
fn public_report_page() -> String {
    let origin = poz2_version::baked_web_origin().unwrap_or(poz2_version::DEFAULT_WEB_ORIGIN);
    format!("{}/bugs", origin.trim_end_matches('/'))
}

/// The target for an `update.json` (if any): a configured portal wins, then the repository of a
/// fork, else the public site.
pub fn report_target(cfg: Option<&crate::updater::UpdateConfig>) -> ReportTarget {
    if let Some(site) = cfg.and_then(crate::updater::UpdateConfig::bug_report_site) {
        return ReportTarget::Site(site);
    }
    match cfg.map(crate::updater::UpdateConfig::repo).filter(|repo| *repo != poz2_version::github_repo()) {
        Some(fork) => ReportTarget::GitHub(fork.to_string()),
        None => ReportTarget::Site(public_report_page()),
    }
}

/// The link for `target`, this binary's build, and the match's `map` and `army`.
pub fn report_url_for(target: &ReportTarget, map: Option<&str>, army: Option<Faction>) -> String {
    match target {
        ReportTarget::Site(site) => bug_report_url(
            site,
            &poz2_version::bug_report_build(),
            map.map(public_map_name).as_deref(),
            army.map(web_army_label),
        ),
        ReportTarget::GitHub(repo) => github_issue_url(
            repo,
            &IssueFacts {
                version: poz2_version::POZ2_VERSION,
                commit: poz2_version::POZ2_GIT_SHA,
                os: std::env::consts::OS,
                arch: std::env::consts::ARCH,
                map,
                faction: army.map(|f| f.display_name()),
            },
        ),
    }
}

/// The link for this binary's build, from the running program's `update.json`.
pub fn this_build_report_url(map: Option<&str>, army: Option<Faction>) -> String {
    let cfg = crate::updater::find_live_update_json().and_then(|(_, cfg)| cfg.ok());
    report_url_for(&report_target(cfg.as_ref()), map, army)
}

/// The community site's page that links a Steam account to `player`'s key, with the proof that
/// whoever made the link at `unix_secs` holds that key. Without it anybody could link their own
/// Steam account to a key they read somewhere. The site takes a proof for a few minutes only
/// ([`poz2_version::verify_link_proof`]), so make the link when it is opened.
///
/// A name nobody picked is left out: the site then takes the Steam name.
pub fn steam_link_url(origin: &str, player: &poz2_net::PlayerIdentity, player_name: &str, unix_secs: u64) -> String {
    let mut url = format!("{origin}/link?pubkey={}", player.pubkey_hex());
    let name = player_name.trim();
    if !name.is_empty() && !poz2_version::is_default_player_name(name) {
        url.push_str("&name=");
        url.push_str(&encode_uri_component(name));
    }
    url.push_str(&format!("&ts={unix_secs}&sig={}", player.sign_link_proof(unix_secs)));
    url
}

/// The command that opens `url` in the default browser on this platform.
pub fn browser_command(url: &str) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // `start` is a cmd built-in. The URL goes inside quotes on a raw command line so
        // cmd never splits it at `&`; the empty "" is `start`'s window title.
        let mut cmd = Command::new("cmd");
        cmd.raw_arg(format!("/C start \"\" \"{url}\""));
        // CREATE_NO_WINDOW: no console flashes up from the windowed game.
        cmd.creation_flags(0x0800_0000);
        cmd
    }
    #[cfg(target_os = "macos")]
    {
        let mut cmd = Command::new("open");
        cmd.arg(url);
        cmd
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let mut cmd = Command::new("xdg-open");
        cmd.arg(url);
        cmd
    }
}

/// The command that shows `folder` in this platform's file manager.
pub fn folder_command(folder: &Path) -> Command {
    let mut cmd = Command::new(if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    });
    cmd.arg(folder);
    cmd
}

/// Open `url` in the default browser without waiting for it.
pub fn open_in_browser(url: &str) -> io::Result<()> {
    launch(browser_command(url))
}

/// Start `opener` and leave it to it.
pub fn launch(mut opener: Command) -> io::Result<()> {
    let mut child = opener
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    // Reap the opener when it exits so it does not linger as a zombie.
    std::thread::Builder::new()
        .name("bug-report-opener".to_string())
        .spawn(move || {
            let _ = child.wait();
        })?;
    Ok(())
}

/// Open the bug-report site for this build and log the link (`poz2.log`). Returns
/// a line for the player: the link on success, the error and the link otherwise.
pub fn open_bug_report(map: Option<&str>, army: Option<Faction>) -> String {
    let url = this_build_report_url(map, army);
    match open_in_browser(&url) {
        Ok(()) => {
            crate::startup::log_line(&format!("Report Bug: opened {url}"));
            if url.len() > 160 {
                "Opened a pre-filled bug report in your browser.".to_string()
            } else {
                format!("Opened the bug-report page in your browser: {url}")
            }
        }
        Err(err) => {
            crate::startup::log_line(&format!("Report Bug: could not start a browser ({err}); link: {url}"));
            format!("Could not open a browser ({err}). Report bugs at {url}")
        }
    }
}

/// The lobby's Report Bug button (no match running: only the build is filled in).
pub fn handle_lobby_report_bug_button(
    press_q: Query<&Interaction, (Changed<Interaction>, With<crate::lobby::LobbyReportBugButton>)>,
    mut lobby: ResMut<crate::lobby::LobbyState>,
) {
    if press_q.iter().any(|i| *i == Interaction::Pressed) {
        lobby.status_text = open_bug_report(None, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SITE: &str = "https://bugs.example.net/";

    /// The value of `key` in the query of `url`.
    fn query<'a>(url: &'a str, key: &str) -> Option<&'a str> {
        let (_, query) = url.split_once('?')?;
        query.split('&').find_map(|pair| pair.split_once('=').filter(|(k, _)| *k == key)).map(|(_, value)| value)
    }

    #[test]
    fn the_steam_link_page_gets_the_key_the_escaped_name_and_a_proof() {
        use poz2_version::{LinkProofError, verify_link_proof};
        const NOW: u64 = 1_798_300_000;
        let player = poz2_net::PlayerIdentity::generate().unwrap();
        let url = steam_link_url("https://site.example", &player, " Jäger & Co ", NOW);
        let (key, sig) = (player.pubkey_hex(), player.sign_link_proof(NOW));
        assert_eq!(url, format!("https://site.example/link?pubkey={key}&name=J%C3%A4ger%20%26%20Co&ts={NOW}&sig={sig}"));

        // What the site reads out of it.
        let (key, sig) = (query(&url, "pubkey").unwrap(), query(&url, "sig").unwrap());
        let ts: u64 = query(&url, "ts").unwrap().parse().unwrap();
        assert_eq!(verify_link_proof(key, ts, sig, NOW + 60), Ok(()));
        assert_eq!(verify_link_proof(key, ts + 1, sig, NOW), Err(LinkProofError::BadSignature), "for this time only");
        assert_eq!(verify_link_proof(key, ts, sig, NOW + 86_400), Err(LinkProofError::OutOfDate));
        let other = poz2_net::PlayerIdentity::generate().unwrap().pubkey_hex();
        assert_eq!(verify_link_proof(&other, ts, sig, NOW), Err(LinkProofError::BadSignature), "for this key only");
    }

    #[test]
    fn a_name_nobody_picked_is_not_in_the_steam_link() {
        let player = poz2_net::PlayerIdentity::generate().unwrap();
        for name in ["Commander", " commander ", "COMMANDER", "Comm\u{200b}ander", "", "  "] {
            let url = steam_link_url("https://site.example", &player, name, 1_798_300_000);
            assert_eq!(query(&url, "name"), None, "{name:?}: {url}");
            assert!(query(&url, "ts").is_some() && query(&url, "sig").is_some_and(|sig| sig.len() == 128), "{url}");
        }
        let url = steam_link_url("https://site.example", &player, "Commander Anna", 1_798_300_000);
        assert_eq!(query(&url, "name"), Some("Commander%20Anna"));
    }

    #[test]
    fn url_carries_build_map_and_army() {
        assert_eq!(
            bug_report_url(SITE, "0.65.0-abc1234", Some("Langres"), Some("Soviet")),
            "https://bugs.example.net/?build=0.65.0-abc1234&map=Langres&army=Soviet"
        );
    }

    #[test]
    fn url_encodes_spaces_and_reserved_characters() {
        assert_eq!(
            bug_report_url(SITE, "0.65.0-abc1234", Some("Road to Kharkov"), Some("OKW")),
            "https://bugs.example.net/?build=0.65.0-abc1234&map=Road+to+Kharkov&army=OKW"
        );
        assert_eq!(encode_query_value("a&b=c?d#e/f+g%h"), "a%26b%3Dc%3Fd%23e%2Ff%2Bg%25h");
        assert_eq!(encode_query_value("\"quoted\" 'x'"), "%22quoted%22+%27x%27");
        // Non-ASCII map titles go out as UTF-8 bytes.
        assert_eq!(encode_query_value("Łódź"), "%C5%81%C3%B3d%C5%BA");
        assert_eq!(encode_query_value("Hill_331.v2~"), "Hill_331.v2~");
    }

    #[test]
    fn url_leaves_out_blank_map_and_army() {
        assert_eq!(bug_report_url(SITE, "0.65.0-abc1234", None, None), "https://bugs.example.net/?build=0.65.0-abc1234");
        assert_eq!(
            bug_report_url(SITE, "0.65.0-abc1234", Some("  "), Some("")),
            "https://bugs.example.net/?build=0.65.0-abc1234"
        );
        assert_eq!(
            bug_report_url(SITE, "0.65.0-abc1234", None, Some("British")),
            "https://bugs.example.net/?build=0.65.0-abc1234&army=British"
        );
        // A configured page with its own query string gets `&`.
        assert_eq!(
            bug_report_url("https://bugs.example.net/form?src=game", "0.65.0-abc1234", None, None),
            "https://bugs.example.net/form?src=game&build=0.65.0-abc1234"
        );
    }

    #[test]
    fn m76_configured_portal_wins_then_legacy_server_then_a_fork_then_the_public_site() {
        use crate::updater::UpdateConfig;
        let explicit = UpdateConfig::parse(
            r#"{"url":"https://friends.example","token":"tok-123456789012","bug_report_url":"https://bugs.example/"}"#,
        )
        .unwrap();
        assert_eq!(report_target(Some(&explicit)), ReportTarget::Site("https://bugs.example/".into()));
        let legacy = UpdateConfig::parse(r#"{"url":"https://friends.example","token":"tok-123456789012"}"#).unwrap();
        assert_eq!(report_target(Some(&legacy)), ReportTarget::Site("https://friends.example/".into()));
        let url = report_url_for(&report_target(Some(&legacy)), Some("Semoisky"), Some(Faction::UsForces));
        let build = format!("{}-{}", poz2_version::POZ2_VERSION, poz2_version::POZ2_GIT_SHA);
        assert_eq!(url, format!("https://friends.example/?build={build}&map=Semoisky&army=USF"));
        assert!(!url.contains("tok-"), "the token never goes into a link");
        let fork = UpdateConfig::parse(r#"{"github_repo":"me/fork"}"#).unwrap();
        assert_eq!(report_target(Some(&fork)), ReportTarget::GitHub("me/fork".into()));
        let own = UpdateConfig::parse(&format!(r#"{{"github_repo":"{}"}}"#, poz2_version::github_repo())).unwrap();
        for public in [None, Some(&own)] {
            assert_eq!(report_target(public), ReportTarget::Site(public_report_page()));
        }
    }

    /// Nobody needs an account to report a bug from a public release.
    #[test]
    fn a_public_release_opens_the_form_of_the_projects_site() {
        let build = format!("{}-{}", poz2_version::POZ2_VERSION, poz2_version::POZ2_GIT_SHA);
        let origin = poz2_version::baked_web_origin().unwrap_or(poz2_version::DEFAULT_WEB_ORIGIN);
        let page = format!("{origin}/bugs");
        let from_match = report_url_for(&report_target(None), Some("Road to Kharkov"), Some(Faction::Okw));
        assert_eq!(from_match, format!("{page}?build={build}&map=Road+to+Kharkov&army=OKW"));
        assert_eq!(report_url_for(&report_target(None), None, None), format!("{page}?build={build}"));
        assert!(!from_match.contains("github"), "{from_match}");
        if poz2_version::baked_web_origin() == Some(poz2_version::DEFAULT_WEB_ORIGIN) {
            assert!(from_match.starts_with("https://poz2.org/bugs?build="), "{from_match}");
        }
    }

    #[test]
    fn m76_github_issue_url_is_prefilled_and_encoded() {
        let facts = IssueFacts {
            version: "0.76.0",
            commit: "abc1234",
            os: "linux",
            arch: "x86_64",
            map: Some("Road to Kharkov"),
            faction: Some("US Forces"),
        };
        let url = github_issue_url("some-org/poz2", &facts);
        assert!(url.starts_with("https://github.com/some-org/poz2/issues/new?labels=bug&title="), "{url}");
        assert!(url.contains("title=%5Bv0.76.0%5D%20Bug%20on%20Road%20to%20Kharkov%20%28US%20Forces%29%3A%20"), "{url}");
        let body = url.split("&body=").nth(1).unwrap();
        for part in [
            "%2A%2AVersion%3A%2A%2A%20v0.76.0%20%28abc1234%29%0A",
            "%2A%2AOS%3A%2A%2A%20linux%20x86_64%0A",
            "%2A%2AMap%3A%2A%2A%20Road%20to%20Kharkov%0A",
            "%2A%2AFaction%3A%2A%2A%20US%20Forces%0A",
            "%23%23%23%20What%20happened%3F",
            "%23%23%23%20Steps%20to%20reproduce",
        ] {
            assert!(body.contains(part), "{part} missing from {body}");
        }
        // Only unreserved characters and %XX escapes reach the address bar.
        let query = url.split_once('?').unwrap().1;
        assert!(
            query.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~%=&".contains(&b)),
            "{query}"
        );
        assert_eq!(encode_uri_component("a b\n&=?#/+é"), "a%20b%0A%26%3D%3F%23%2F%2B%C3%A9");
        // From the main menu: no map, no faction.
        let menu = github_issue_url("o/r", &IssueFacts { map: None, faction: None, ..facts });
        assert!(menu.contains("title=%5Bv0.76.0%5D%20Bug%3A%20"), "{menu}");
        assert!(menu.contains("%28not%20in%20a%20match%29"), "{menu}");
    }

    #[test]
    fn m76_no_report_link_leaks_private_data() {
        // A mod map loaded from a private folder: only its name goes out.
        let facts = IssueFacts {
            version: poz2_version::POZ2_VERSION,
            commit: poz2_version::POZ2_GIT_SHA,
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            map: Some("/srv/players/alice/secret-folder/maps/my_map.sgb"),
            faction: Some("Soviet"),
        };
        let url = github_issue_url(poz2_version::github_repo(), &facts);
        assert!(url.contains("my_map"), "{url}");
        let decoded = percent_decode(&url);
        for private in ["/srv/", "alice", "secret-folder", ".sgb", "\\"] {
            assert!(!decoded.contains(private), "{private} leaked: {decoded}");
        }
        // Nothing from this machine's environment: user, home, host, program or data folder.
        let mut secrets: Vec<String> = ["HOME", "USER", "USERNAME", "USERPROFILE", "HOSTNAME", "COMPUTERNAME", "APPDATA"]
            .iter()
            .filter_map(|v| std::env::var(v).ok())
            .filter(|v| v.len() >= 3)
            .collect();
        if let Ok(exe) = std::env::current_exe() {
            secrets.push(exe.display().to_string());
        }
        if let Some(dir) = poz2_vfs::poz2_data_dir() {
            secrets.push(dir.display().to_string());
        }
        for target in [ReportTarget::GitHub("o/r".into()), ReportTarget::Site(public_report_page())] {
            let live = report_url_for(&target, Some("Langres"), Some(Faction::Okw));
            let live_decoded = percent_decode(&live);
            for secret in &secrets {
                assert!(!decoded.contains(secret.as_str()) && !live_decoded.contains(secret.as_str()), "leaked {secret}");
            }
            for word in ["token", "password", concat!("192", ".168."), "@"] {
                assert!(!live_decoded.to_ascii_lowercase().contains(word), "{word} in {live_decoded}");
            }
        }
    }

    fn percent_decode(s: &str) -> String {
        let b = s.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'%'
                && i + 2 < b.len()
                && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
            {
                out.push(v);
                i += 3;
                continue;
            }
            out.push(b[i]);
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    #[test]
    fn m76_public_map_name_strips_paths_and_extensions() {
        assert_eq!(public_map_name("Langres"), "Langres");
        assert_eq!(public_map_name("data/scenarios/mp/2p_langres.sgb"), "2p_langres");
        assert_eq!(public_map_name(r"C:\Users\x\maps\Hill 331.sgb"), "Hill 331");
        assert_eq!(public_map_name(&"x".repeat(200)).len(), 64);
    }

    #[test]
    fn army_labels_match_the_report_form_choices() {
        // The site's `ARMIES` list (poz2-web validate.rs) refuses any other spelling.
        let form = include_str!("../../poz2-web/src/assets/index.html");
        for faction in Faction::all() {
            let label = web_army_label(faction);
            assert!(form.contains(&format!("<option>{label}</option>")), "{label} is not a form choice");
        }
    }

    #[test]
    fn browser_command_is_the_platform_opener() {
        let url = "https://bugs.example.net/?build=0.65.0-abc1234&map=A+B&army=OKW";
        let cmd = browser_command(url);
        let program = cmd.get_program().to_string_lossy().into_owned();
        if cfg!(windows) {
            assert_eq!(program, "cmd");
        } else if cfg!(target_os = "macos") {
            assert_eq!(program, "open");
        } else {
            assert_eq!(program, "xdg-open");
            let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
            assert_eq!(args, vec![url.to_string()], "the URL is one argument, untouched");
        }
        let folder = Path::new("My Games/replays & more");
        let args: Vec<_> = folder_command(folder).get_args().map(|a| a.to_owned()).collect();
        assert_eq!(args, [folder.as_os_str()], "the folder is one argument, spaces and all");
    }
}
