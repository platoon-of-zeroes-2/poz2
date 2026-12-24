//! Milestone 76 (BUG-431): `poz2 keygen`, `poz2 sign-release` and `poz2 verify-release`.
//!
//! - `keygen` writes a fresh Ed25519 release key pair: `poz2-release.key` (the secret seed,
//!   64 hex digits, mode 0600) and `poz2-release.pub` (the public key). It prints only the
//!   public key, refuses to overwrite a key, and refuses any folder inside a git work tree,
//!   so the secret never lands in a repository.
//! - `sign-release` writes `<file>.sig` beside each file. The secret comes from
//!   `--key-file` or the `POZ2_RELEASE_SIGNING_KEY` environment variable (the CI secret);
//!   it is never printed.
//! - `verify-release` checks `<file>` against `<file>.sig` (or `--sig`) with the public key
//!   baked into this build, `--pubkey` or `--pubkey-file`, and fails hard on any mismatch.
//!
//! The signed message is `"poz2-release-signature-v1\n" || SHA-256(file)`
//! ([`poz2_version::release`]).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use poz2_version::release::{self, SecretKey};

/// The secret key file's name.
pub const SECRET_KEY_FILE: &str = "poz2-release.key";

/// The public key file's name.
pub const PUBLIC_KEY_FILE: &str = "poz2-release.pub";

/// Where `keygen` writes when no `--out-dir` is given: `~/.config/poz2/release-keys`
/// (`%APPDATA%\poz2\release-keys` on Windows).
pub fn default_key_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        return poz2_vfs::poz2_data_dir().map(|d| d.join("release-keys"));
    }
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| poz2_vfs::paths::home_dir().map(|h| h.join(".config")))
        .map(|c| c.join("poz2").join("release-keys"))
}

/// The git work tree holding `dir` (or its nearest existing ancestor), if any.
pub fn enclosing_git_tree(dir: &Path) -> Option<PathBuf> {
    let abs = if dir.is_absolute() {
        dir.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(dir)
    };
    abs.ancestors().find(|a| a.join(".git").exists()).map(Path::to_path_buf)
}

/// `poz2 keygen`: returns the public key's hex.
pub fn keygen(out_dir: &Path, force: bool) -> Result<String> {
    if let Some(tree) = enclosing_git_tree(out_dir) {
        bail!(
            "refusing to write a release secret key inside the git work tree {}; pick a folder outside any repository",
            tree.display()
        );
    }
    let secret_path = out_dir.join(SECRET_KEY_FILE);
    let public_path = out_dir.join(PUBLIC_KEY_FILE);
    if !force && (secret_path.exists() || public_path.exists()) {
        bail!(
            "{} already holds a release key; pass --force to replace it (every published build then needs the new public key)",
            out_dir.display()
        );
    }
    std::fs::create_dir_all(out_dir).with_context(|| format!("create {}", out_dir.display()))?;
    let key = SecretKey::generate().map_err(anyhow::Error::msg)?;
    let public_hex = release::hex(&key.public_key());
    write_private(&secret_path, &format!("{}\n", key.to_hex()))?;
    std::fs::write(&public_path, format!("{public_hex}\n"))
        .with_context(|| format!("write {}", public_path.display()))?;
    Ok(public_hex)
}

/// Write `text` readable by the owner only (0600 on Unix).
fn write_private(path: &Path, text: &str) -> Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .with_context(|| format!("write {}", path.display()))?;
        f.write_all(text.as_bytes())
            .with_context(|| format!("write {}", path.display()))?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, text).with_context(|| format!("write {}", path.display()))
    }
}

/// The signing key: `--key-file`, else `$POZ2_RELEASE_SIGNING_KEY`. Errors never quote it.
pub fn load_signing_key(key_file: Option<&Path>, env_value: Option<String>) -> Result<SecretKey> {
    let text = match key_file {
        Some(path) => std::fs::read_to_string(path)
            .with_context(|| format!("read the release key file {}", path.display()))?,
        None => env_value.filter(|v| !v.trim().is_empty()).with_context(|| {
            format!("no release signing key: pass --key-file or set {}", release::SIGNING_KEY_ENV)
        })?,
    };
    SecretKey::from_hex(&text).map_err(anyhow::Error::msg)
}

/// `<file>.sig`.
pub fn sig_path_for(file: &Path) -> PathBuf {
    let mut name = file.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(release::SIG_SUFFIX);
    file.with_file_name(name)
}

/// Sign `file` with `key`, writing `<file>.sig`. Returns the signature path.
pub fn sign_file(key: &SecretKey, file: &Path) -> Result<PathBuf> {
    let digest = release::sha256_file(file).with_context(|| format!("read {}", file.display()))?;
    let sig = key.sign_digest(&digest);
    let out = sig_path_for(file);
    std::fs::write(&out, format!("{sig}\n")).with_context(|| format!("write {}", out.display()))?;
    Ok(out)
}

/// The public key to verify with: `--pubkey`, `--pubkey-file`, else the baked one.
pub fn resolve_public_key(pubkey: Option<&str>, pubkey_file: Option<&Path>) -> Result<[u8; 32]> {
    if let Some(hex) = pubkey {
        return release::parse_public_key(hex).map_err(|e| anyhow::anyhow!("--pubkey: {e}"));
    }
    if let Some(path) = pubkey_file {
        let text = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        return release::parse_public_key(&text).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()));
    }
    release::baked_public_key().with_context(|| {
        "this build has no baked release public key (development build); pass --pubkey or --pubkey-file".to_string()
    })
}

/// Verify `file` against `sig` (default `<file>.sig`) with `public_key`.
pub fn verify_file(public_key: &[u8; 32], file: &Path, sig: Option<&Path>) -> Result<()> {
    let sig_path = sig.map_or_else(|| sig_path_for(file), Path::to_path_buf);
    let sig_text = std::fs::read_to_string(&sig_path)
        .with_context(|| format!("read the signature {}", sig_path.display()))?;
    let digest = release::sha256_file(file).with_context(|| format!("read {}", file.display()))?;
    release::verify_digest(public_key, &digest, &sig_text)
        .map_err(|e| anyhow::anyhow!("{}: {e}", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        // Outside any git work tree: the system temp folder.
        let dir = std::env::temp_dir().join(format!("poz2-release-cmd-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn keygen_sign_and_verify_a_binary() {
        let dir = temp_dir("roundtrip");
        if enclosing_git_tree(&dir).is_some() {
            return; // an unusual temp folder inside a repository: keygen refuses by design
        }
        let public_hex = keygen(&dir.join("keys"), false).unwrap();
        assert_eq!(public_hex.len(), 64);
        let secret = std::fs::read_to_string(dir.join("keys").join(SECRET_KEY_FILE)).unwrap();
        assert!(!secret.contains(&public_hex), "the secret file holds the seed, not the public key");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join("keys").join(SECRET_KEY_FILE)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // No silent overwrite.
        assert!(keygen(&dir.join("keys"), false).is_err());

        let key = load_signing_key(Some(&dir.join("keys").join(SECRET_KEY_FILE)), None).unwrap();
        let bin = dir.join("poz2-client-linux");
        let data: Vec<u8> = (0..500_000u32).map(|i| (i % 249) as u8).collect();
        std::fs::write(&bin, &data).unwrap();
        let sig = sign_file(&key, &bin).unwrap();
        assert_eq!(sig, dir.join("poz2-client-linux.sig"));
        let public = resolve_public_key(Some(&public_hex), None).unwrap();
        verify_file(&public, &bin, None).unwrap();
        let from_file = resolve_public_key(None, Some(&dir.join("keys").join(PUBLIC_KEY_FILE))).unwrap();
        assert_eq!(from_file, public);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn one_byte_tampered_binary_fails_verification() {
        let dir = temp_dir("tamper");
        let key = SecretKey::from_hex(&"9c".repeat(32)).unwrap();
        let bin = dir.join("poz2-client-windows.exe");
        let mut data: Vec<u8> = (0..65_536u32).map(|i| (i % 241) as u8).collect();
        std::fs::write(&bin, &data).unwrap();
        sign_file(&key, &bin).unwrap();
        verify_file(&key.public_key(), &bin, None).unwrap();
        data[30_000] ^= 0x80;
        std::fs::write(&bin, &data).unwrap();
        let err = verify_file(&key.public_key(), &bin, None).unwrap_err().to_string();
        assert!(err.contains("does not match"), "{err}");
        // A missing signature fails too.
        std::fs::remove_file(sig_path_for(&bin)).unwrap();
        assert!(verify_file(&key.public_key(), &bin, None).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn keygen_refuses_a_git_work_tree() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        if enclosing_git_tree(here).is_some() {
            let err = keygen(&here.join("target-keys-should-not-exist"), false).unwrap_err().to_string();
            assert!(err.contains("git work tree"), "{err}");
            assert!(!here.join("target-keys-should-not-exist").exists());
        }
    }

    #[test]
    fn signing_key_comes_from_the_file_or_the_environment_and_is_never_echoed() {
        let secret = "ab".repeat(32);
        assert!(load_signing_key(None, Some(secret.clone())).is_ok());
        let err = load_signing_key(None, None).err().unwrap().to_string();
        assert!(err.contains("POZ2_RELEASE_SIGNING_KEY"), "{err}");
        let err = load_signing_key(None, Some(format!("{secret}ff"))).err().unwrap().to_string();
        assert!(!err.contains("abab"), "{err}");
        assert!(resolve_public_key(Some("nope"), None).is_err());
    }
}
