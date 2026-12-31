//! POZ2 build stamp and lobby build comparison (Milestone 65).
//!
//! Versions follow `0.<milestone>.<patch>`: Milestone 65 ships as `0.65.0`. The workspace
//! `Cargo.toml` holds the number; `build.rs` adds the short git commit and the source stamp.
//!
//! Three spellings of the same build, each for one reader:
//!
//! | Function | Example | Used by |
//! | --- | --- | --- |
//! | [`build_version_label`] | `v0.65.0 (abc1234)` | window, menus, `poz2.log` |
//! | [`wire_version`] | `0.65.0+abc1234.t0123456789ab` | lobby `client_version` fields |
//! | [`bug_report_build`] | `0.65.0-abc1234` | `?build=` of the bug-report site |
//!
//! Lockstep multiplayer needs every player on the same build, or the simulations drift
//! apart (a desync). [`check_lobby_builds`] is the one rule both the clients and the
//! session server use to spot a player on another build.
//!
//! # Which builds are the same (PT-10)
//!
//! A release is built from the development repository (the website's download) and again from
//! the public one (GitHub Releases). The code is the same and the commit ids are not, so the
//! commit alone called two players on one release a mismatch. The wire spelling therefore
//! carries two names, and each has its readers:
//!
//! - the **commit** (`abc1234`), shown to people, and compared with a release manifest's
//!   `commit` by the updater and the LAN host offer;
//! - the **source stamp** (`t` and 12 hex digits), a hash of the tracked `Cargo.toml` and
//!   `crates/`. It is the same in both repositories and changes with any committed code
//!   change, so two development builds of one version still never pass for each other.
//!
//! [`builds_match`] decides by the source stamp when both sides have one. A build of
//! uncommitted code, or made without git, has none and is compared by commit as before.

mod link_proof;
mod player_tag;
pub mod release;
#[cfg(test)]
mod tree_stamp;

pub use link_proof::{LINK_PROOF_MAX_SKEW_SECS, LinkProofError, link_proof_message, sign_link_proof, verify_link_proof};
pub use player_tag::{
    MAX_TAG_CHARS, PLAYER_ID_DIGITS, PLAYER_TAG_DIGITS, discriminator_from_player_id, discriminator_from_pubkey, format_tag,
    player_id_from_pubkey, same_name, split_tag, tag_among, tag_is_of, tell_apart,
};

/// Milestone 76 (BUG-430): the product's name everywhere a player reads it.
pub const PRODUCT_NAME: &str = "Platoon of Zeroes 2";

/// The short name: binaries (`poz2`, `poz2-client`, `poz2-server`, `poz2-web`), data
/// folders and log lines.
pub const PRODUCT_SHORT: &str = "POZ2";

/// The lobby banner's title line.
pub const PRODUCT_BANNER: &str = "PLATOON OF ZEROES 2";

/// The name a game plays under until its player picks one. Everybody starts with it, so nobody
/// may hold it: the matchmaker refuses to register it and the website never links it.
pub const DEFAULT_PLAYER_NAME: &str = "Commander";

/// Whether `name` reads as [`DEFAULT_PLAYER_NAME`]: in any case, with blanks around it, or with
/// characters in it that show nothing.
pub fn is_default_player_name(name: &str) -> bool {
    let unseen = |c: char| {
        c.is_control() || matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    let seen: String = name.chars().filter(|c| !unseen(*c)).collect();
    seen.trim().eq_ignore_ascii_case(DEFAULT_PLAYER_NAME)
}

/// The open-source legal and trademark notice (README, `--help`, setup screen).
pub const LEGAL_NOTICE: &str = "From-scratch open-source engine compatible with Company of Heroes 2; \
contains zero copyrighted game assets; requires a legally owned Steam copy; not affiliated with \
or endorsed by Relic Entertainment or SEGA.";

/// GitHub repository (`owner/name`) used when the build baked none (`POZ2_GITHUB_REPO`)
/// and `update.json` names none. The updater never installs anything from it without a
/// valid Ed25519 signature.
pub const DEFAULT_GITHUB_REPO: &str = "platoon-of-zeroes/poz2";

/// The repository baked at build time (`POZ2_GITHUB_REPO`), else [`DEFAULT_GITHUB_REPO`].
pub fn github_repo() -> &'static str {
    let baked = env!("POZ2_GITHUB_REPO_BAKED");
    if is_valid_github_repo(baked) { baked } else { DEFAULT_GITHUB_REPO }
}

/// Public community website origin used when `update.json` names none and
/// `POZ2_WEB_ORIGIN` was not overridden (or disabled with `none`) at build time.
pub const DEFAULT_WEB_ORIGIN: &str = "https://poz2.org";

/// Community site origin baked at build time (`POZ2_WEB_ORIGIN`, defaulting to
/// [`DEFAULT_WEB_ORIGIN`]; `None` only when explicitly built with `POZ2_WEB_ORIGIN=none`).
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

/// PT-10: the canonical source stamp, 12 hex digits, or `""` when the build cannot vouch for
/// its source (uncommitted code, or no git). See the crate documentation.
pub const POZ2_TREE_STAMP: &str = env!("POZ2_TREE_STAMP");

/// What [`wire_version`] returns.
pub const WIRE_VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "+", env!("POZ2_WIRE_BUILD"));

/// What sets the source stamp apart from the commit before it in a wire version.
const TREE_MARK: &str = ".t";

/// Hex digits in a source stamp.
const TREE_STAMP_LEN: usize = 12;

/// Commit placeholder when the build had no git information.
pub const UNKNOWN_SHA: &str = "unknown";

/// `v0.65.0 (abc1234)`.
pub fn build_version_label() -> String {
    format!("v{POZ2_VERSION} ({POZ2_GIT_SHA})")
}

/// `0.65.0+abc1234.t0123456789ab`: the build a client announces in a lobby, or
/// `0.65.0+abc1234` when it has no source stamp ([`POZ2_TREE_STAMP`]).
pub fn wire_version() -> String {
    WIRE_VERSION.to_string()
}

/// `0.65.0-abc1234`: the `build` a bug report carries.
pub fn bug_report_build() -> String {
    format!("{POZ2_VERSION}-{POZ2_GIT_SHA}")
}

/// Split `0.65.0+abc1234` into `("0.65.0", "abc1234")`. A missing commit reads as
/// [`UNKNOWN_SHA`]. A source stamp is left out ([`wire_tree_stamp`] reads it).
pub fn split_wire(wire: &str) -> (&str, &str) {
    let (version, sha, _) = wire_parts(wire);
    (version, sha)
}

/// The source stamp of `0.65.0+abc1234.t0123456789ab`, when it carries one.
pub fn wire_tree_stamp(wire: &str) -> Option<&str> {
    wire_parts(wire).2
}

/// Version, commit and source stamp of an announced build.
fn wire_parts(wire: &str) -> (&str, &str, Option<&str>) {
    let (version, build) = wire.split_once('+').unwrap_or((wire, ""));
    let build = build.trim();
    let is_stamp = |s: &str| {
        s.len() == TREE_STAMP_LEN && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    };
    let (sha, tree) = match build.rsplit_once(TREE_MARK) {
        Some((sha, tree)) if is_stamp(tree) => (sha, Some(tree)),
        _ => (build, None),
    };
    (version.trim(), if sha.is_empty() { UNKNOWN_SHA } else { sha }, tree)
}

/// Whether two announced builds can share a lockstep match: the same version and the same
/// code. The source stamps settle it when both builds have one, whatever their commits are
/// (PT-10); else the commits must agree, where both are known. An empty announcement (a build
/// from before Milestone 65, which sends none) never matches a real one.
pub fn builds_match(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim(), b.trim());
    if a == b {
        return true;
    }
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let (va, sa, ta) = wire_parts(a);
    let (vb, sb, tb) = wire_parts(b);
    va == vb
        && match (ta, tb) {
            (Some(ta), Some(tb)) => ta == tb,
            _ => sa == sb || sa == UNKNOWN_SHA || sb == UNKNOWN_SHA,
        }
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
    fn the_default_player_name_is_known_in_any_spelling() {
        for name in ["Commander", " commander\t", "COMMANDER", "Comm\u{200b}ander \u{feff}"] {
            assert!(is_default_player_name(name), "{name:?}");
        }
        for name in ["", "Commander Ann", "Comm ander", "Kommander"] {
            assert!(!is_default_player_name(name), "{name:?}");
        }
    }

    #[test]
    fn stamp_has_the_workspace_version_and_a_commit() {
        assert!(!POZ2_VERSION.is_empty());
        assert!(POZ2_VERSION.starts_with("0."));
        assert!(!POZ2_GIT_SHA.is_empty());
        assert!(!POZ2_GIT_SHA.contains(char::is_whitespace));
        assert_eq!(build_version_label(), format!("v{POZ2_VERSION} ({POZ2_GIT_SHA})"));
        let stamp = if POZ2_TREE_STAMP.is_empty() { String::new() } else { format!(".t{POZ2_TREE_STAMP}") };
        assert_eq!(wire_version(), format!("{POZ2_VERSION}+{POZ2_GIT_SHA}{stamp}"));
        // What the updater, the LAN host offer and the lobby read back out of it.
        assert_eq!(split_wire(&wire_version()), (POZ2_VERSION, POZ2_GIT_SHA));
        assert_eq!(wire_tree_stamp(&wire_version()).unwrap_or(""), POZ2_TREE_STAMP);
        if POZ2_GIT_SHA != UNKNOWN_SHA {
            assert_eq!(display_wire(&wire_version()), build_version_label());
        }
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

    /// The live playtest: v0.93.1 from the website and v0.93.1 from GitHub Releases.
    #[test]
    fn pt10_one_release_from_two_repositories_matches() {
        let (site, github) = ("0.93.1+d50dee1.t685587d0fedf", "0.93.1+8b25c8b.t685587d0fedf");
        assert!(builds_match(site, github) && builds_match(github, site));
        assert!(!builds_match("0.93.1+d50dee1", "0.93.1+8b25c8b"), "the commits alone do not");
        let check = check_lobby_builds(site, [seat("Me", site, true), seat("Bob", github, false)]);
        assert_eq!(check, LobbyBuildCheck::Match);
        assert_eq!(first_build_conflict([seat("Me", site, false), seat("Bob", github, false)]), None);
        assert_eq!(display_wire(github), "v0.93.1 (8b25c8b)", "the stamp is not for people");
    }

    #[test]
    fn pt10_the_stamp_never_joins_different_code() {
        let ours = "0.94.0+abc1234.t0123456789ab";
        // Two development builds of one version.
        assert!(!builds_match(ours, "0.94.0+def5678.tba9876543210"));
        // Two stamps settle it, even when the commits agree or one is unknown.
        assert!(!builds_match(ours, "0.94.0+abc1234.tba9876543210"));
        assert!(!builds_match(ours, "0.94.0+unknown.tba9876543210"));
        // Another version, whatever the stamp.
        assert!(!builds_match(ours, "0.94.1+abc1234.t0123456789ab"));
        // One side without a stamp (uncommitted code, no git): the commit decides, as before.
        assert!(builds_match(ours, "0.94.0+abc1234"));
        assert!(!builds_match(ours, "0.94.0+def5678"));
        assert!(builds_match(ours, "0.94.0+unknown"));
        assert!(!builds_match(ours, ""));
    }

    #[test]
    fn pt10_only_a_wellformed_stamp_is_one() {
        assert_eq!(split_wire(" 0.94.0+abc1234.t0123456789ab "), ("0.94.0", "abc1234"));
        assert_eq!(wire_tree_stamp("0.94.0+abc1234.t0123456789ab"), Some("0123456789ab"));
        for blank in ["0.94.0", "0.94.0+", "0.94.0+ ", "0.94.0+.t0123456789ab"] {
            assert_eq!(split_wire(blank), ("0.94.0", UNKNOWN_SHA), "{blank}");
        }
        // Anything else stays part of the commit text (`POZ2_GIT_SHA` may be a CI label).
        for sha in ["ci.t12", "abc1234.t0123456789a", "abc1234.t0123456789abc", "abc1234.t0123456789AB", "abc1234.t", "v1.test"] {
            let wire = format!("0.94.0+{sha}");
            assert_eq!(split_wire(&wire), ("0.94.0", sha));
            assert_eq!(wire_tree_stamp(&wire), None, "{sha}");
        }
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
