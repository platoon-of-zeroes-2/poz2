//! Stamps the short git commit into `POZ2_GIT_SHA` at compile time, and bakes the release
//! public key and GitHub repository (Milestone 76).
//!
//! The commit comes from, in order: the `POZ2_GIT_SHA` environment variable (CI or a
//! source tarball; the pre-rebrand `OPENCOH2_GIT_SHA` is still honoured), then the
//! repository's own `.git` files read directly (no `git` binary needed, and no "dubious
//! ownership" refusal in CI containers), else `unknown`.
//!
//! - `POZ2_RELEASE_PUBKEY`: the 32-byte Ed25519 release public key as 64 hex digits
//!   (`poz2 keygen` prints it). Unset or malformed: a development build that verifies no
//!   signed release and so never installs one from GitHub or a lobby host.
//! - `POZ2_GITHUB_REPO`: `owner/name` of the public repository whose GitHub Releases the
//!   updater and the bug reporter use (CI sets it to `${{ github.repository }}`).
//!
//! PT-10: `POZ2_TREE_STAMP` is the canonical source stamp (`src/tree_stamp.rs`) that lobbies
//! compare. It is the same for the same code in the development and the public repository,
//! whose commit ids differ, and empty when the code differs from `HEAD` or git cannot tell.
//!
//! Watched are the files that can change the answer: `HEAD`, the current branch's ref or its
//! folder and `packed-refs`, so a new commit re-runs this script once; and `poz2-net` with the
//! crates below it, so uncommitted simulation code loses the stamp. An edit there rebuilds the
//! client, the server and the tools anyway. An edit to those alone re-runs nothing.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

#[path = "src/tree_stamp.rs"]
mod tree_stamp;

/// `poz2-net` and every crate it builds on: the code that must agree in a lockstep match.
const LOCKSTEP_CRATES: [&str; 6] =
    ["poz2-net", "poz2-sim", "poz2-map", "poz2-rgd", "poz2-vfs", "poz2-chunky"];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/tree_stamp.rs");
    for var in [
        "POZ2_GIT_SHA",
        "OPENCOH2_GIT_SHA",
        "POZ2_RELEASE_PUBKEY",
        "POZ2_GITHUB_REPO",
        "POZ2_WEB_ORIGIN",
    ] {
        println!("cargo:rerun-if-env-changed={var}");
    }
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let from_env = |name: &str| {
        env::var(name)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let sha = from_env("POZ2_GIT_SHA")
        .or_else(|| from_env("OPENCOH2_GIT_SHA"))
        .or_else(|| sha_from_git_files(&manifest))
        .map(|s| short_sha(&s))
        .unwrap_or_else(|| "unknown".to_string());
    println!("cargo:rustc-env=POZ2_GIT_SHA={sha}");

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let tree = tree_stamp::tree_stamp(&manifest, &out_dir).unwrap_or_default();
    println!("cargo:rustc-env=POZ2_TREE_STAMP={tree}");
    // The build a client announces: the commit, then the source stamp when there is one.
    let wire_build = if tree.is_empty() { sha } else { format!("{sha}.t{tree}") };
    println!("cargo:rustc-env=POZ2_WIRE_BUILD={wire_build}");
    for name in LOCKSTEP_CRATES {
        for part in ["src", "Cargo.toml"] {
            let path = manifest.join("..").join(name).join(part);
            // Cargo re-runs the script on every build for a watched path that is not there.
            if path.exists() {
                watch(&path);
            }
        }
    }

    // The release public key: exactly 64 hex digits, else a development build.
    let pubkey = match from_env("POZ2_RELEASE_PUBKEY") {
        Some(hex) if hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()) => {
            hex.to_ascii_lowercase()
        }
        Some(_) => {
            println!(
                "cargo:warning=POZ2_RELEASE_PUBKEY is not 64 hex digits; building without a release key (development mode)"
            );
            String::new()
        }
        None => String::new(),
    };
    println!("cargo:rustc-env=POZ2_RELEASE_PUBKEY_BAKED={pubkey}");

    // The public GitHub repository, `owner/name`; anything else keeps the default.
    let repo = from_env("POZ2_GITHUB_REPO")
        .filter(|r| valid_repo(r))
        .unwrap_or_default();
    println!("cargo:rustc-env=POZ2_GITHUB_REPO_BAKED={repo}");

    // Community site origin (`https://host[:port]`) for standalone builds without an
    // `update.json` file beside the binary. Defaults to the public project site unless
    // explicitly disabled with `POZ2_WEB_ORIGIN=none`.
    let web_origin = match from_env("POZ2_WEB_ORIGIN") {
        Some(v) if v.eq_ignore_ascii_case("none") || v.eq_ignore_ascii_case("off") => String::new(),
        Some(v) => {
            let trimmed = v.trim_end_matches('/').to_string();
            if trimmed.starts_with("https://")
                && trimmed.len() > "https://".len()
                && !trimmed.contains(char::is_whitespace)
            {
                trimmed
            } else {
                String::new()
            }
        }
        None => "https://poz2.org".to_string(),
    };
    println!("cargo:rustc-env=POZ2_WEB_ORIGIN_BAKED={web_origin}");
}

/// `owner/name`, each 1-100 characters of letters, digits, `.`, `_`, `-`.
fn valid_repo(repo: &str) -> bool {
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

/// First 7 characters of a hex commit id, lower-cased; anything else is passed through
/// (trimmed to 16 characters) so an override like `ci-1234` still shows.
fn short_sha(sha: &str) -> String {
    let sha = sha.trim();
    if sha.len() >= 7 && sha.chars().all(|c| c.is_ascii_hexdigit()) {
        sha[..7].to_ascii_lowercase()
    } else {
        sha.chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            .take(16)
            .collect()
    }
}

fn watch(path: &Path) {
    println!("cargo:rerun-if-changed={}", path.display());
}

/// Walk up from the crate to the first `.git` (a folder, or a worktree's `gitdir:` file)
/// and resolve `HEAD` to a commit id.
fn sha_from_git_files(start: &Path) -> Option<String> {
    let dot_git = start.ancestors().map(|dir| dir.join(".git")).find(|p| p.exists())?;
    let git_dir = if dot_git.is_file() {
        let text = fs::read_to_string(&dot_git).ok()?;
        let rel = text.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim();
        let dir = dot_git.parent()?.join(rel);
        watch(&dot_git);
        dir
    } else {
        dot_git
    };
    // A linked worktree keeps its branches in the main repository (`commondir`).
    let common_dir = fs::read_to_string(git_dir.join("commondir"))
        .ok()
        .map(|rel| git_dir.join(rel.trim()))
        .unwrap_or_else(|| git_dir.clone());

    let head_path = git_dir.join("HEAD");
    watch(&head_path);
    let head = fs::read_to_string(&head_path).ok()?;
    let head = head.trim();
    let Some(refname) = head.strip_prefix("ref:").map(str::trim) else {
        return Some(head.to_string()); // detached HEAD holds the commit itself
    };
    for dir in [&git_dir, &common_dir] {
        let loose = dir.join(refname);
        if loose.is_file() {
            watch(&loose);
            if let Ok(id) = fs::read_to_string(&loose) {
                let id = id.trim();
                if !id.is_empty() {
                    return Some(id.to_string());
                }
            }
        }
    }
    // No loose ref yet: watch its folder (the first commit on a packed branch writes it)
    // and the packed list.
    if let Some(parent) = common_dir.join(refname).parent()
        && parent.is_dir()
    {
        watch(parent);
    }
    let packed_path = common_dir.join("packed-refs");
    if packed_path.is_file() {
        watch(&packed_path);
        let packed = fs::read_to_string(&packed_path).ok()?;
        return packed.lines().find_map(|line| {
            let (id, name) = line.split_once(' ')?;
            (name.trim() == refname && !id.starts_with('#')).then(|| id.to_string())
        });
    }
    None
}
