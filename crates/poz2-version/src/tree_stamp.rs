//! PT-10: the canonical source stamp, a hash of what git tracks in `Cargo.toml` and
//! `crates/` at `HEAD`.
//!
//! A release is built twice: from the development repository and from the public one, whose
//! commits have other parents and messages, so other ids. The *content* is the same, and git
//! already names content: the blob id of `Cargo.toml` and the tree id of `crates/`. The stamp
//! is a hash of both, and anybody can reproduce it from either repository:
//!
//! ```sh
//! git ls-tree --full-tree HEAD Cargo.toml crates | git hash-object --stdin | cut -c1-12
//! ```
//!
//! Any committed change to the code or the workspace manifest changes it; documentation,
//! scripts and history do not.
//!
//! [`tree_stamp`] answers `None` whenever it cannot vouch for the content: no `git`, no
//! repository, another layout, or tracked files that differ from `HEAD`. Such a build has only
//! its commit id and is compared by that alone.
//!
//! `build.rs` includes this file; the library compiles it for its tests only.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// Hex digits kept.
pub const TREE_STAMP_LEN: usize = 12;

/// What the stamp covers, from the repository root.
const COVERED: [&str; 2] = ["Cargo.toml", "crates"];

/// The stamp of the checkout that holds this crate at `<root>/crates/poz2-version`.
/// `scratch` is a folder this may write to.
pub fn tree_stamp(crate_dir: &Path, scratch: &Path) -> Option<String> {
    stamp_with(crate_dir, None).or_else(|| {
        // Git refuses a checkout another user owns ("dubious ownership"), which is what a CI
        // container sees. This build runs the checkout's code anyway, so trust it, for these
        // read-only commands alone. Older versions of git take the setting from a file only.
        let config = scratch.join("tree-stamp.gitconfig");
        fs::write(&config, "[safe]\n\tdirectory = *\n").ok()?;
        stamp_with(crate_dir, Some(&config))
    })
}

fn stamp_with(crate_dir: &Path, config: Option<&Path>) -> Option<String> {
    let git = |args: &[&str]| run_git(crate_dir, config, args, "");
    // The repository must be this project's, not one that happens to contain a source tarball.
    if git(&["rev-parse", "--show-prefix"])?.trim_end() != "crates/poz2-version/" {
        return None;
    }
    // Staged or not, a change to a tracked file is not in `HEAD`. Untracked files are left out:
    // none is compiled in without a change to a tracked one (a `mod` line, a manifest).
    let covered = COVERED.map(|path| format!(":(top){path}"));
    let mut status = vec!["status", "--porcelain", "--untracked-files=no", "--"];
    status.extend(covered.iter().map(String::as_str));
    if !git(&status)?.trim().is_empty() {
        return None;
    }
    let mut ls_tree = vec!["ls-tree", "--full-tree", "HEAD"];
    ls_tree.extend(COVERED);
    let listing = git(&ls_tree)?;
    if listing.lines().count() != COVERED.len() {
        return None;
    }
    let id = run_git(crate_dir, config, &["hash-object", "--stdin"], &listing)?;
    id.get(..TREE_STAMP_LEN).map(str::to_string)
}

/// What a git command prints when given `input`, or `None` when it fails.
fn run_git(dir: &Path, config: Option<&Path>, args: &[&str], input: &str) -> Option<String> {
    let mut cmd = Command::new("git");
    // A build started from a git hook inherits these, and they would name another repository.
    for var in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_PREFIX"] {
        cmd.env_remove(var);
    }
    if let Some(config) = config {
        cmd.env("GIT_CONFIG_GLOBAL", config);
    }
    // No index refresh on disk (another git may be running), no fsmonitor hook.
    let mut child = cmd
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false", "-C"])
        .arg(dir)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    if !input.is_empty() {
        child.stdin.as_mut()?.write_all(input.as_bytes()).ok()?;
    }
    // Closes the input, then reads to the end.
    let out = child.wait_with_output().ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    struct Repo(PathBuf);

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    impl Repo {
        /// A committed checkout with this project's layout; `story` is all that differs
        /// between two of them.
        fn new(story: &str) -> Repo {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let repo = Repo(std::env::temp_dir().join(format!("poz2-tree-stamp-{}-{n}", std::process::id())));
            let _ = fs::remove_dir_all(&repo.0);
            repo.write("Cargo.toml", "[workspace]\n");
            repo.write("README.md", story);
            repo.write("crates/poz2-version/src/lib.rs", "// version\n");
            repo.write("crates/poz2-sim/src/lib.rs", "pub const HP: u32 = 80;\n");
            repo.git(&["init", "-q"]);
            repo.commit(story);
            repo
        }

        fn write(&self, path: &str, text: &str) {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        fn git(&self, args: &[&str]) -> String {
            let who = ["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false"];
            run_git(&self.0, None, &[&who, args].concat(), "").unwrap_or_else(|| panic!("git {args:?}"))
        }

        fn commit(&self, message: &str) {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "--no-verify", "-m", message]);
        }

        fn head(&self) -> String {
            self.git(&["rev-parse", "HEAD"])
        }

        fn stamp(&self) -> Option<String> {
            tree_stamp(&self.0.join("crates/poz2-version"), &self.0.join(".git"))
        }
    }

    /// The live playtest's bug: one release, two repositories, two commit ids.
    #[test]
    fn pt10_two_histories_of_the_same_code_share_a_stamp() {
        let (private, public) = (Repo::new("work in progress"), Repo::new("Release v0.93.1"));
        assert_ne!(private.head(), public.head());
        let stamp = private.stamp().expect("a clean checkout has a stamp");
        assert_eq!(stamp.len(), TREE_STAMP_LEN);
        assert!(stamp.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')), "{stamp}");
        assert_eq!(public.stamp().as_ref(), Some(&stamp));

        // A commit that touches documentation only is still the same build.
        let before = private.head();
        private.write("docs/plan.md", "later");
        private.commit("docs");
        assert_ne!(private.head(), before);
        assert_eq!(private.stamp(), Some(stamp));
    }

    #[test]
    fn pt10_any_committed_code_or_manifest_change_is_another_stamp() {
        let repo = Repo::new("a");
        let mut seen = vec![repo.stamp().unwrap()];
        for (path, text) in [
            ("crates/poz2-sim/src/lib.rs", "pub const HP: u32 = 81;\n"),
            ("crates/poz2-sim/src/new.rs", ""),
            ("Cargo.toml", "[workspace]\nresolver = \"2\"\n"),
        ] {
            repo.write(path, text);
            repo.commit(path);
            let stamp = repo.stamp().unwrap();
            assert!(!seen.contains(&stamp), "{path}");
            seen.push(stamp);
        }
    }

    #[test]
    fn pt10_uncommitted_code_has_no_stamp() {
        let repo = Repo::new("a");
        let clean = repo.stamp();
        assert!(clean.is_some());
        for path in ["crates/poz2-sim/src/lib.rs", "Cargo.toml"] {
            let was = fs::read_to_string(repo.0.join(path)).unwrap();
            repo.write(path, "# edited\n");
            assert_eq!(repo.stamp(), None, "{path}");
            repo.git(&["add", "-A"]);
            assert_eq!(repo.stamp(), None, "{path}, staged");
            repo.write(path, &was);
            repo.git(&["add", "-A"]);
            assert_eq!(repo.stamp(), clean, "{path}, put back");
        }
        // Neither of these is part of the build.
        repo.write("README.md", "edited");
        repo.write("crates/poz2-sim/notes.txt", "untracked");
        assert_eq!(repo.stamp(), clean);
    }

    #[test]
    fn pt10_no_repository_or_another_one_has_no_stamp() {
        let repo = Repo::new("a");
        // The sources unpacked somewhere inside another project's repository.
        repo.write("vendor/poz2/crates/poz2-version/src/lib.rs", "");
        repo.commit("vendor");
        assert_eq!(tree_stamp(&repo.0.join("vendor/poz2/crates/poz2-version"), &repo.0), None);
        fs::remove_dir_all(repo.0.join(".git")).unwrap();
        assert_eq!(tree_stamp(&repo.0.join("crates/poz2-version"), &repo.0), None);
    }
}
