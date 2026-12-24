//! Milestone 76 (BUG-431): signed lobby-host version sync.
//!
//! A LAN host announces, beside its own build, the signed release it runs: the exact
//! `manifest.json` text a release published and that manifest's Ed25519 signature
//! (`manifest.json.sig`). A joining player on an older build can then offer to update to
//! the host's version, and installs it only after:
//!
//! 1. the manifest's signature verifies against the release public key baked into the
//!    joiner's own build ([`poz2_version::release`]), and
//! 2. the downloaded binary's size and SHA-256 equal the signed manifest's.
//!
//! The host never sends a binary and is never trusted on its own word: an offer without a
//! valid signature is refused unless the player opted in to unsigned custom builds
//! (`"allow_unsigned": true` in `update.json`), and even then the SHA-256 is checked.
//!
//! Where a host finds its release (the first that matches this binary's build):
//! - `manifest.json` + `manifest.json.sig` beside the program (release bundles ship them);
//! - `release/manifest.json` + `.sig` in the data folder (the updater saves them after a
//!   verified install).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Name of a release manifest.
pub const MANIFEST_NAME: &str = "manifest.json";

/// Name of a release manifest's detached signature.
pub const MANIFEST_SIG_NAME: &str = "manifest.json.sig";

/// Folder (in the data folder) where the updater keeps the installed release's manifest.
pub const INSTALLED_RELEASE_DIR: &str = "release";

/// Largest manifest a host may offer, in bytes.
pub const MAX_OFFER_MANIFEST_BYTES: usize = 64 * 1024;

/// The release a LAN host runs, as announced in [`crate::MatchLobbyConfig::host_release`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostReleaseOffer {
    /// The host's build ([`poz2_version::wire_version`], `0.77.0+abc1234`).
    pub wire_version: String,
    /// The release's `manifest.json`, byte for byte as signed.
    pub manifest: String,
    /// Its Ed25519 signature, 128 hex digits (empty for an unsigned custom build).
    #[serde(default)]
    pub signature: String,
}

/// How far a joiner can trust an offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OfferTrust {
    /// The signature verified against the joiner's baked release key.
    Signed,
    /// No or a bad signature, accepted because the player opted in to unsigned builds.
    UnsignedOptIn,
}

/// The two fields of a manifest an offer is checked against.
#[derive(Debug, Deserialize)]
struct ManifestHead {
    version: String,
    commit: String,
}

impl HostReleaseOffer {
    /// Check the offer: well-formed, matching the host's announced build, and signed by
    /// `public_key` (or `allow_unsigned`). Errors are lines for the player.
    pub fn verify(&self, public_key: Option<&[u8; 32]>, allow_unsigned: bool) -> Result<OfferTrust, String> {
        if self.manifest.len() > MAX_OFFER_MANIFEST_BYTES {
            return Err("the host's release manifest is too large; refusing it".to_string());
        }
        let head: ManifestHead = serde_json::from_str(&self.manifest)
            .map_err(|_| "the host's release manifest is not valid; refusing it".to_string())?;
        let (version, sha) = poz2_version::split_wire(&self.wire_version);
        if head.version.trim() != version || !(sha == poz2_version::UNKNOWN_SHA || head.commit.trim() == sha) {
            return Err(format!(
                "the host's release manifest (v{} ({})) is not the build it runs ({}); refusing it",
                head.version.trim(),
                head.commit.trim(),
                poz2_version::display_wire(&self.wire_version)
            ));
        }
        let signed = match public_key {
            Some(key) if !self.signature.trim().is_empty() => {
                poz2_version::release::verify_bytes(key, self.manifest.as_bytes(), &self.signature)
            }
            Some(_) => Err(poz2_version::release::VerifyError::MalformedSignature),
            None => Err(poz2_version::release::VerifyError::NoPublicKey),
        };
        match signed {
            Ok(()) => Ok(OfferTrust::Signed),
            Err(_) if allow_unsigned => Ok(OfferTrust::UnsignedOptIn),
            Err(poz2_version::release::VerifyError::NoPublicKey) => Err(
                "this build has no release key, so it cannot verify the host's signed release (unsigned custom builds need \"allow_unsigned\": true in update.json)"
                    .to_string(),
            ),
            Err(_) => Err(
                "the host's release is unsigned or its signature does not verify; refusing it (unsigned custom builds need \"allow_unsigned\": true in update.json)"
                    .to_string(),
            ),
        }
    }
}

/// Read the offer in `dir` (`manifest.json` + optional `manifest.json.sig`) when its
/// manifest names the build `wire` (`0.77.0+abc1234`). `None` otherwise.
pub fn offer_from_dir(dir: &Path, wire: &str) -> Option<HostReleaseOffer> {
    let manifest = std::fs::read_to_string(dir.join(MANIFEST_NAME)).ok()?;
    if manifest.len() > MAX_OFFER_MANIFEST_BYTES {
        return None;
    }
    let head: ManifestHead = serde_json::from_str(&manifest).ok()?;
    let (version, sha) = poz2_version::split_wire(wire);
    if head.version.trim() != version || head.commit.trim() != sha {
        return None;
    }
    let signature = std::fs::read_to_string(dir.join(MANIFEST_SIG_NAME))
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    Some(HostReleaseOffer {
        wire_version: wire.to_string(),
        manifest,
        signature,
    })
}

/// The folders a host looks in for its own release, in order.
pub fn offer_dirs(exe_dir: Option<PathBuf>, data_dir: Option<PathBuf>) -> Vec<PathBuf> {
    exe_dir
        .into_iter()
        .chain(data_dir.map(|d| d.join(INSTALLED_RELEASE_DIR)))
        .collect()
}

/// This binary's own release offer, when it was installed from a published release.
pub fn local_release_offer() -> Option<HostReleaseOffer> {
    let wire = poz2_version::wire_version();
    offer_dirs(poz2_vfs::paths::exe_dir(), poz2_vfs::poz2_data_dir())
        .iter()
        .find_map(|dir| offer_from_dir(dir, &wire))
}

#[cfg(test)]
mod tests {
    use super::*;
    use poz2_version::release::{SecretKey, hex};

    fn manifest(version: &str, commit: &str) -> String {
        format!(
            "{{\"version\":\"{version}\",\"commit\":\"{commit}\",\"platforms\":{{\"linux\":{{\"file\":\"poz2-client-linux\",\"size\":3,\"sha256\":\"{}\"}}}}}}",
            "a".repeat(64)
        )
    }

    fn signed_offer(key: &SecretKey, version: &str, commit: &str) -> HostReleaseOffer {
        let manifest = manifest(version, commit);
        HostReleaseOffer {
            wire_version: format!("{version}+{commit}"),
            signature: key.sign_bytes(manifest.as_bytes()),
            manifest,
        }
    }

    #[test]
    fn signed_offer_verifies_and_tampering_is_refused() {
        let key = SecretKey::from_hex(&"11".repeat(32)).unwrap();
        let public = key.public_key();
        let offer = signed_offer(&key, "0.77.0", "abc1234");
        assert_eq!(offer.verify(Some(&public), false), Ok(OfferTrust::Signed));
        // One byte of the manifest changed (a different SHA-256): refused.
        let mut tampered = offer.clone();
        tampered.manifest = tampered.manifest.replacen("\"size\":3", "\"size\":4", 1);
        assert!(tampered.verify(Some(&public), false).is_err());
        // Signed by another key: refused.
        let other = SecretKey::from_hex(&"22".repeat(32)).unwrap();
        assert!(offer.verify(Some(&other.public_key()), false).is_err());
        // Unsigned: refused, unless opted in.
        let unsigned = HostReleaseOffer { signature: String::new(), ..offer.clone() };
        assert!(unsigned.verify(Some(&public), false).unwrap_err().contains("allow_unsigned"));
        assert_eq!(unsigned.verify(Some(&public), true), Ok(OfferTrust::UnsignedOptIn));
        // A development build (no key) cannot verify, but may opt in.
        assert!(offer.verify(None, false).is_err());
        assert_eq!(offer.verify(None, true), Ok(OfferTrust::UnsignedOptIn));
    }

    #[test]
    fn offer_must_name_the_hosts_own_build() {
        let key = SecretKey::from_hex(&"33".repeat(32)).unwrap();
        let mut offer = signed_offer(&key, "0.77.0", "abc1234");
        offer.wire_version = "0.78.0+abc1234".to_string();
        let err = offer.verify(Some(&key.public_key()), true).unwrap_err();
        assert!(err.contains("not the build it runs"), "{err}");
        let garbage = HostReleaseOffer {
            wire_version: "0.77.0+abc1234".into(),
            manifest: "not json".into(),
            signature: hex(&[0; 64]),
        };
        assert!(garbage.verify(Some(&key.public_key()), true).is_err());
    }

    #[test]
    fn host_reads_its_offer_only_for_its_own_build() {
        let dir = std::env::temp_dir().join(format!("poz2-offer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(offer_from_dir(&dir, "0.77.0+abc1234"), None);
        let key = SecretKey::from_hex(&"44".repeat(32)).unwrap();
        let text = manifest("0.77.0", "abc1234");
        std::fs::write(dir.join(MANIFEST_NAME), &text).unwrap();
        // No signature file: an unsigned offer.
        let offer = offer_from_dir(&dir, "0.77.0+abc1234").unwrap();
        assert_eq!(offer.signature, "");
        std::fs::write(dir.join(MANIFEST_SIG_NAME), format!("{}\n", key.sign_bytes(text.as_bytes()))).unwrap();
        let offer = offer_from_dir(&dir, "0.77.0+abc1234").unwrap();
        assert_eq!(offer.verify(Some(&key.public_key()), false), Ok(OfferTrust::Signed));
        // Another build (a stale manifest) offers nothing.
        assert_eq!(offer_from_dir(&dir, "0.77.0+def5678"), None);
        assert_eq!(offer_from_dir(&dir, "0.78.0+abc1234"), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn offer_dirs_are_the_program_folder_then_the_data_release_folder() {
        let dirs = offer_dirs(Some(PathBuf::from("/exe")), Some(PathBuf::from("/data")));
        assert_eq!(dirs, vec![PathBuf::from("/exe"), PathBuf::from("/data").join("release")]);
        assert!(offer_dirs(None, None).is_empty());
    }

    #[test]
    fn offer_round_trips_through_the_lobby_wire_format() {
        let key = SecretKey::from_hex(&"55".repeat(32)).unwrap();
        let offer = signed_offer(&key, "0.77.0", "abc1234");
        let json = serde_json::to_string(&offer).unwrap();
        let back: HostReleaseOffer = serde_json::from_str(&json).unwrap();
        assert_eq!(back, offer);
        // The manifest's bytes survive exactly, so the signature still verifies.
        assert_eq!(back.verify(Some(&key.public_key()), false), Ok(OfferTrust::Signed));
    }
}
