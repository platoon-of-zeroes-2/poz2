//! Default locations of the private research data (retail truth dumps, replays,
//! audits). That data never lives in the repository: by default it sits under
//! `~/data-home/ai-data/` in the user's home folder. Set `POZ2_RESEARCH_DIR` to
//! point every default at another folder instead.
//!
//! The constants in the audit modules are written as `~/data-home/ai-data/...`
//! strings so they can stay `&str` defaults for clap; [`expand`] turns them into
//! real paths, and [`parse_path`] does the same for paths typed on the command line.

use std::ffi::OsString;
use std::path::PathBuf;

/// Environment variable that replaces `~/data-home/ai-data` in every default.
pub const RESEARCH_DIR_ENV: &str = "POZ2_RESEARCH_DIR";

/// Prefix every research default starts with.
pub const RESEARCH_PREFIX: &str = "~/data-home/ai-data/";

/// Expand a research path: the research prefix follows `POZ2_RESEARCH_DIR` when it
/// is set, and a leading `~/` becomes the home folder. Anything else is unchanged.
pub fn expand(path: &str) -> PathBuf {
    expand_with(
        path,
        std::env::var_os(RESEARCH_DIR_ENV),
        std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")),
    )
}

fn expand_with(path: &str, research_dir: Option<OsString>, home: Option<OsString>) -> PathBuf {
    if let Some(rest) = path.strip_prefix(RESEARCH_PREFIX)
        && let Some(dir) = research_dir.filter(|dir| !dir.is_empty())
    {
        return PathBuf::from(dir).join(rest);
    }
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = home.filter(|home| !home.is_empty())
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(path)
}

/// clap value parser: expands `~/` and the research prefix in an argument or default.
pub fn parse_path(value: &str) -> Result<PathBuf, std::convert::Infallible> {
    Ok(expand(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn research_prefix_follows_the_override() {
        let got = expand_with(
            "~/data-home/ai-data/opencoh2-decompile/a.json",
            Some("/srv/research".into()),
            Some("/users/friend".into()),
        );
        assert_eq!(got, PathBuf::from("/srv/research/opencoh2-decompile/a.json"));
    }

    #[test]
    fn tilde_becomes_the_home_folder() {
        let got = expand_with("~/data-home/ai-data/x.json", None, Some("/users/friend".into()));
        assert_eq!(got, PathBuf::from("/users/friend/data-home/ai-data/x.json"));
        let got = expand_with("~/data-home/ai-data/x.json", Some("".into()), Some("/u".into()));
        assert_eq!(got, PathBuf::from("/u/data-home/ai-data/x.json"));
    }

    #[test]
    fn other_paths_are_unchanged() {
        assert_eq!(
            expand_with("out/report.json", Some("/r".into()), Some("/u".into())),
            PathBuf::from("out/report.json")
        );
        assert_eq!(
            expand_with("~/x", None, None),
            PathBuf::from("~/x"),
            "no home folder: the path is left as typed"
        );
    }

    #[test]
    fn defaults_name_no_personal_folder() {
        for default in [
            crate::deep_audit::DEFAULT_OUT,
            crate::movement_truth::DEFAULT_MOVEMENT_OUT,
            crate::movement_truth::DEFAULT_TECH_OUT,
            crate::parity_audit::DEFAULT_REPORT_OUT,
            crate::replay_index::DEFAULT_REPLAY_DIR,
            crate::replay_index::DEFAULT_OUT_DIR,
            crate::squad_kit_audit::DEFAULT_OUT,
            crate::truth_extract::DEFAULT_TRUTH_OUT,
            crate::upgrades_audit::DEFAULT_OUT,
        ] {
            assert!(default.starts_with(RESEARCH_PREFIX), "{default}");
        }
    }
}
