//! POZ2 build stamp and lobby build comparison (Milestone 65).
//!
//! Versions follow `0.<milestone>.<patch>`: Milestone 65 ships as `0.65.0`. The workspace
//! `Cargo.toml` holds the number; `build.rs` adds the short git commit.
//!
//! Three spellings of the same build, each for one reader:
//!
//! | Function | Example | Used by |
//! | --- | --- | --- |
//! | [`build_version_label`] | `v0.65.0 (abc1234)` | window, menus, `poz2.log` |
//! | [`wire_version`] | `0.65.0+abc1234` | lobby `client_version` fields |
//! | [`bug_report_build`] | `0.65.0-abc1234` | `?build=` of the bug-report site |
//!
//! Lockstep multiplayer needs every player on the same build, or the simulations drift
//! apart (a desync). [`check_lobby_builds`] is the one rule both the clients and the
//! session server use to spot a player on another build.

pub mod release;

/// Milestone 76 (BUG-430): the product's name everywhere a player reads it.
pub const PRODUCT_NAME: &str = "Platoon of Zeroes 2";

/// The short name: binaries (`poz2`, `poz2-client`, `poz2-server`, `poz2-web`), data
/// folders and log lines.
pub const PRODUCT_SHORT: &str = "POZ2";

/// The lobby banner's title line.
pub const PRODUCT_BANNER: &str = "PLATOON OF ZEROES 2";

/// The open-source legal and trademark notice (README, `--help`, setup screen).
pub const LEGAL_NOTICE: &str = "From-scratch open-source engine compatible with Company of Heroes 2; \
contains zero copyrighted game assets; requires a legally owned Steam copy; not affiliated with \
or endorsed by Relic Entertainment or SEGA.";

/// GitHub repository (`owner/name`) used when the build baked none (`POZ2_GITHUB_REPO`)
/// and `update.json` names none. The updater never installs anything from it without a
/// valid Ed25519 signature.
pub const DEFAULT_GITHUB_REPO: &str = "platoon-of-zeroes-2/poz2";

/// The repository baked at build time (`POZ2_GITHUB_REPO`), else [`DEFAULT_GITHUB_REPO`].
pub fn github_repo() -> &'static str {
    let baked = env!("POZ2_GITHUB_REPO_BAKED");
    if is_valid_github_repo(baked) { baked } else { DEFAULT_GITHUB_REPO }
}

/// Optional community site origin baked at build time (`POZ2_WEB_ORIGIN`, e.g. `https://...`).
pub fn baked_web_origin() -> Option<&'static str> {
    let baked = env!("POZ2_WEB_ORIGIN_BAKED");
    (!baked.is_empty()).then_some(baked)
}

/// `owner/name`, each 1-100 characters of letters, digits, `.`, `_`, `-` (no leading dot).
pub fn is_valid_github_repo(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let ok = |p: Option<&str>| {
        p.is_some_and(|p| {
            !p.is_empty()
                && p.len() <= 100
                && !p.starts_with('.')
                && p.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        })
    };
    ok(parts.next()) && ok(parts.next()) && parts.next().is_none()
}

/// `0.66.0` (or `v0.66.0`) -> `(0, 66, 0)`.
pub fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    let mut it = v.trim().trim_start_matches('v').split('.');
    let major = it.next()?.parse().ok()?;
    let minor = it.next()?.parse().ok()?;
    let patch = it.next()?.parse().ok()?;
    it.next().is_none().then_some((major, minor, patch))
}

/// Whether the announced build `wire` (`0.77.0+abc1234`) has a newer version than this
/// binary. Same version on another commit is not "newer".
pub fn wire_is_newer_than_local(wire: &str) -> bool {
    let (version, _) = split_wire(wire);
    match (parse_version(version), parse_version(POZ2_VERSION)) {
        (Some(theirs), Some(ours)) => theirs > ours,
        _ => false,
    }
}

/// Workspace version, e.g. `0.65.0`.
pub const POZ2_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Short git commit this binary was built from, or `unknown`.
pub const POZ2_GIT_SHA: &str = env!("POZ2_GIT_SHA");

/// `0.65.0 (abc1234)`: what every binary's `--version` prints after its name.
pub const VERSION_WITH_SHA: &str = concat!(env!("CARGO_PKG_VERSION"), " (", env!("POZ2_GIT_SHA"), ")");

/// Commit placeholder when the build had no git information.
pub const UNKNOWN_SHA: &str = "unknown";

/// `v0.65.0 (abc1234)`.
pub fn build_version_label() -> String {
    format!("v{POZ2_VERSION} ({POZ2_GIT_SHA})")
}

/// `0.65.0+abc1234`: the build a client announces in a lobby.
pub fn wire_version() -> String {
    format!("{POZ2_VERSION}+{POZ2_GIT_SHA}")
}

/// `0.65.0-abc1234`: the `build` a bug report carries.
pub fn bug_report_build() -> String {
    format!("{POZ2_VERSION}-{POZ2_GIT_SHA}")
}

/// Split `0.65.0+abc1234` into `("0.65.0", "abc1234")`. A missing commit reads as
/// [`UNKNOWN_SHA`].
pub fn split_wire(wire: &str) -> (&str, &str) {
    let wire = wire.trim();
    match wire.split_once('+') {
        Some((version, sha)) if !sha.trim().is_empty() => (version.trim(), sha.trim()),
        Some((version, _)) => (version.trim(), UNKNOWN_SHA),
        None => (wire, UNKNOWN_SHA),
    }
}

/// Whether two announced builds can share a lockstep match: the same version and, when
/// both know it, the same commit. An empty announcement (a build from before Milestone 65,
/// which sends none) never matches a real one.
pub fn builds_match(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim(), b.trim());
    if a == b {
        return true;
    }
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let (va, sa) = split_wire(a);
    let (vb, sb) = split_wire(b);
    va == vb && (sa == sb || sa == UNKNOWN_SHA || sb == UNKNOWN_SHA)
}

/// A lobby build for people: `v0.64.0 (abc1234)`, `v0.65.0`, or, for an empty
/// announcement, `an older build (before v0.65)`.
pub fn display_wire(wire: &str) -> String {
    let wire = wire.trim();
    if wire.is_empty() {
        return "an older build (before v0.65)".to_string();
    }
    match split_wire(wire) {
        (version, UNKNOWN_SHA) => format!("v{version}"),
        (version, sha) => format!("v{version} ({sha})"),
    }
}

/// One lobby seat as [`check_lobby_builds`] sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeatBuild<'a> {
    pub name: &'a str,
    /// The seat's announced build (`""` when it announced none).
    pub client_version: &'a str,
    /// The local player's own seat.
    pub is_local: bool,
}

/// A human seat whose build differs from the local one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildMismatch {
    pub name: String,
    pub client_version: String,
}

/// What [`check_lobby_builds`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum LobbyBuildCheck {
    /// Every human seat runs the local build (or the lobby holds nobody else yet).
    #[default]
    Match,
    /// The host or server does not pass builds on (it predates Milestone 65), so nothing
    /// can be checked. Not blocking: such a server cannot carry a mismatch warning either.
    Unchecked,
    /// These seats run another build.
    Mismatch(Vec<BuildMismatch>),
}

impl LobbyBuildCheck {
    pub fn is_mismatch(&self) -> bool {
        matches!(self, Self::Mismatch(list) if !list.is_empty())
    }

    /// The red lobby banner, or `None` when nothing is wrong:
    /// `VERSION MISMATCH: Bob is on v0.64.0 (abc1234) — everyone must run the same build
    /// (v0.65.0 (def5678)) to avoid desyncs`.
    pub fn banner(&self, local_wire: &str) -> Option<String> {
        let Self::Mismatch(list) = self else {
            return None;
        };
        let first = list.first()?;
        let who = if list.len() == 1 {
            format!("{} is on {}", first.name, display_wire(&first.client_version))
        } else {
            let names: Vec<String> = list
                .iter()
                .map(|m| format!("{} ({})", m.name, display_wire(&m.client_version)))
                .collect();
            format!("{} are on other builds", names.join(", "))
        };
        Some(format!(
            "VERSION MISMATCH: {who} \u{2014} everyone must run the same build ({}) to avoid desyncs",
            display_wire(local_wire)
        ))
    }
}

/// Compare every human seat of a lobby with the local build `local_wire`.
///
/// When the local seat's own announcement came back empty, the host or server dropped the
/// field (it predates Milestone 65): [`LobbyBuildCheck::Unchecked`]. Without a local seat
/// (a spectator) the lobby is unchecked only when nobody announced a build.
pub fn check_lobby_builds<'a>(
    local_wire: &str,
    seats: impl IntoIterator<Item = SeatBuild<'a>>,
) -> LobbyBuildCheck {
    let seats: Vec<SeatBuild<'a>> = seats.into_iter().collect();
    let local_seat_blank = seats
        .iter()
        .any(|s| s.is_local && s.client_version.trim().is_empty());
    let has_local = seats.iter().any(|s| s.is_local);
    let all_blank = seats.iter().all(|s| s.client_version.trim().is_empty());
    if local_seat_blank || (!has_local && all_blank && !seats.is_empty()) {
        return LobbyBuildCheck::Unchecked;
    }
    let list: Vec<BuildMismatch> = seats
        .iter()
        .filter(|s| !s.is_local && !builds_match(local_wire, s.client_version))
        .map(|s| BuildMismatch {
            name: s.name.to_string(),
            client_version: s.client_version.trim().to_string(),
        })
        .collect();
    if list.is_empty() {
        LobbyBuildCheck::Match
    } else {
        LobbyBuildCheck::Mismatch(list)
    }
}

/// Server side: the first pair of seats whose builds disagree, as an error line, or
/// `None` when every announced build agrees. Seats that announced nothing count as one
/// "older build" so a pre-Milestone-65 client still blocks a match with new ones, while a
/// lobby of only old clients plays on as before.
pub fn first_build_conflict<'a>(seats: impl IntoIterator<Item = SeatBuild<'a>>) -> Option<String> {
    let seats: Vec<SeatBuild<'a>> = seats.into_iter().collect();
    let first = seats.first()?;
    let other = seats
        .iter()
        .find(|s| !builds_match(first.client_version, s.client_version))?;
    Some(format!(
        "version mismatch: {} is on {} but {} is on {}; everyone must run the same POZ2 build",
        first.name,
        display_wire(first.client_version),
        other.name,
        display_wire(other.client_version)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seat<'a>(name: &'a str, v: &'a str, me: bool) -> SeatBuild<'a> {
        SeatBuild {
            name,
            client_version: v,
            is_local: me,
        }
    }

    #[test]
    fn stamp_has_the_workspace_version_and_a_commit() {
        assert!(!POZ2_VERSION.is_empty());
        assert!(POZ2_VERSION.starts_with("0."));
        assert!(!POZ2_GIT_SHA.is_empty());
        assert!(!POZ2_GIT_SHA.contains(char::is_whitespace));
        assert_eq!(build_version_label(), format!("v{POZ2_VERSION} ({POZ2_GIT_SHA})"));
        assert_eq!(wire_version(), format!("{POZ2_VERSION}+{POZ2_GIT_SHA}"));
        assert_eq!(bug_report_build(), format!("{POZ2_VERSION}-{POZ2_GIT_SHA}"));
        assert_eq!(VERSION_WITH_SHA, format!("{POZ2_VERSION} ({POZ2_GIT_SHA})"));
        assert!(builds_match(&wire_version(), &wire_version()));
    }

    #[test]
    fn m76_brand_and_repo_constants() {
        assert_eq!(PRODUCT_NAME, "Platoon of Zeroes 2");
        assert_eq!(PRODUCT_BANNER, PRODUCT_NAME.to_uppercase());
        assert!(LEGAL_NOTICE.contains("not affiliated with or endorsed by Relic Entertainment or SEGA"));
        assert!(LEGAL_NOTICE.contains("zero copyrighted game assets"));
        assert!(is_valid_github_repo(github_repo()));
        assert!(is_valid_github_repo(DEFAULT_GITHUB_REPO));
        assert!(is_valid_github_repo("Some-Org/poz2.game_x"));
        for bad in ["", "a", "a/", "/b", "a/b/c", "a/.b", "a b/c", "a/b?c", "../x"] {
            assert!(!is_valid_github_repo(bad), "{bad}");
        }
    }

    #[test]
    fn m76_newer_host_detection() {
        assert_eq!(parse_version("v0.76.0"), Some((0, 76, 0)));
        assert_eq!(parse_version("0.76"), None);
        assert!(wire_is_newer_than_local("99.0.0+abc1234"));
        assert!(!wire_is_newer_than_local("0.1.0+abc1234"));
        assert!(!wire_is_newer_than_local(&wire_version()));
        assert!(!wire_is_newer_than_local(""));
        assert!(!wire_is_newer_than_local("garbage"));
    }

    #[test]
    fn workspace_version_follows_the_milestone_scheme() {
        let parts: Vec<&str> = POZ2_VERSION.split('.').collect();
        assert_eq!(parts.len(), 3, "0.<milestone>.<patch>");
        assert_eq!(parts[0], "0");
        assert!(parts[1].parse::<u32>().unwrap() >= 65);
        parts[2].parse::<u32>().unwrap();
    }

    #[test]
    fn builds_compare_version_and_commit() {
        assert!(builds_match("0.65.0+abc1234", "0.65.0+abc1234"));
        assert!(!builds_match("0.65.0+abc1234", "0.65.0+def5678"));
        assert!(!builds_match("0.65.0+abc1234", "0.64.0+abc1234"));
        assert!(builds_match("0.65.0+unknown", "0.65.0+abc1234"));
        assert!(builds_match("0.65.0", "0.65.0+abc1234"));
        assert!(!builds_match("", "0.65.0+abc1234"));
        assert!(!builds_match("0.65.0+abc1234", "  "));
        assert!(builds_match("", ""));
    }

    #[test]
    fn display_names_old_builds() {
        assert_eq!(display_wire("0.64.0+abc1234"), "v0.64.0 (abc1234)");
        assert_eq!(display_wire("0.65.0+unknown"), "v0.65.0");
        assert_eq!(display_wire(""), "an older build (before v0.65)");
    }

    #[test]
    fn lobby_check_flags_a_player_on_another_build() {
        let local = "0.65.0+def5678";
        let check = check_lobby_builds(
            local,
            [seat("Me", local, true), seat("Bob", "0.64.0+abc1234", false), seat("Ann", local, false)],
        );
        assert!(check.is_mismatch());
        let banner = check.banner(local).unwrap();
        assert_eq!(
            banner,
            "VERSION MISMATCH: Bob is on v0.64.0 (abc1234) \u{2014} everyone must run the same build (v0.65.0 (def5678)) to avoid desyncs"
        );
    }

    #[test]
    fn lobby_check_flags_a_pre_milestone_65_client() {
        let local = "0.65.0+def5678";
        let check = check_lobby_builds(local, [seat("Me", local, true), seat("Old", "", false)]);
        let banner = check.banner(local).unwrap();
        assert!(banner.contains("Old is on an older build (before v0.65)"), "{banner}");
    }

    #[test]
    fn lobby_check_names_every_mismatch() {
        let local = "0.65.0+def5678";
        let check = check_lobby_builds(
            local,
            [seat("Me", local, true), seat("A", "0.64.0+1111111", false), seat("B", "", false)],
        );
        let banner = check.banner(local).unwrap();
        assert!(banner.contains("A (v0.64.0 (1111111)), B (an older build"), "{banner}");
        assert!(banner.contains("are on other builds"));
    }

    #[test]
    fn lobby_check_passes_when_everyone_matches() {
        let local = "0.65.0+def5678";
        let check = check_lobby_builds(local, [seat("Me", local, true), seat("Ann", local, false)]);
        assert_eq!(check, LobbyBuildCheck::Match);
        assert_eq!(check.banner(local), None);
        assert_eq!(check_lobby_builds(local, []), LobbyBuildCheck::Match);
    }

    #[test]
    fn old_server_that_drops_the_field_is_unchecked_not_blocking() {
        let local = "0.65.0+def5678";
        // An old server echoes no build for anyone, the local seat included.
        let check = check_lobby_builds(local, [seat("Me", "", true), seat("Bob", "", false)]);
        assert_eq!(check, LobbyBuildCheck::Unchecked);
        assert!(!check.is_mismatch());
        assert_eq!(check.banner(local), None);
        // A spectator of an all-old lobby.
        assert_eq!(
            check_lobby_builds(local, [seat("A", "", false), seat("B", "", false)]),
            LobbyBuildCheck::Unchecked
        );
    }

    #[test]
    fn server_conflict_names_both_sides() {
        assert_eq!(first_build_conflict([seat("A", "0.65.0+1", false), seat("B", "0.65.0+1", false)]), None);
        assert_eq!(first_build_conflict([seat("A", "", false), seat("B", "", false)]), None);
        assert_eq!(first_build_conflict([]), None);
        let line = first_build_conflict([seat("A", "0.65.0+aaaaaaa", false), seat("B", "", false)]).unwrap();
        assert!(line.starts_with("version mismatch: A is on v0.65.0 (aaaaaaa) but B is on an older build"), "{line}");
    }
}
