//! Milestone 76 (BUG-431): Ed25519 release signing.
//!
//! A release is trusted when its bytes carry a valid Ed25519 signature from the release
//! key. What is signed is never the raw file but a short, domain-separated message:
//!
//! ```text
//! "poz2-release-signature-v1\n" || SHA-256(file bytes)
//! ```
//!
//! so a signature made for a release can never be replayed as some other kind of
//! signature, and a large binary is signed and checked by streaming it through SHA-256.
//!
//! - **Signature files** (`<file>.sig`) hold the 64-byte signature as 128 lower-case hex
//!   digits and a newline. Surrounding whitespace is ignored when reading.
//! - **Key files**: the secret key is the 32-byte Ed25519 seed as 64 hex digits (CI keeps
//!   it in the `POZ2_RELEASE_SIGNING_KEY` secret; `poz2 keygen` writes it with mode 0600).
//!   The public key is 64 hex digits too. Errors about a key never repeat the key.
//! - **The baked public key** ([`RELEASE_PUBLIC_KEY_HEX`]) comes from `POZ2_RELEASE_PUBKEY`
//!   at build time. An empty slot is a development build: [`baked_public_key`] is `None`,
//!   and every caller that needs a signature refuses (never "accepts because unchecked").

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};
use zeroize::Zeroize;

/// Domain separator in front of every signed digest.
pub const SIGNING_DOMAIN: &[u8] = b"poz2-release-signature-v1\n";

/// The release public key baked in at build time (`POZ2_RELEASE_PUBKEY`), 64 lower-case
/// hex digits, or `""` in a development build.
pub const RELEASE_PUBLIC_KEY_HEX: &str = env!("POZ2_RELEASE_PUBKEY_BAKED");

/// Environment variable the signing commands read the secret key from (CI secret).
pub const SIGNING_KEY_ENV: &str = "POZ2_RELEASE_SIGNING_KEY";

/// File-name suffix of a detached signature.
pub const SIG_SUFFIX: &str = ".sig";

/// Why a signature did not verify.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifyError {
    /// No public key: a development build without `POZ2_RELEASE_PUBKEY`.
    NoPublicKey,
    /// The public key is not 64 hex digits or not a valid curve point.
    MalformedKey,
    /// The signature text is not 128 hex digits.
    MalformedSignature,
    /// Well-formed, but not made by this key for these bytes (tampered or foreign).
    BadSignature,
}

impl std::fmt::Display for VerifyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            VerifyError::NoPublicKey => {
                "this build has no release public key (development build), so it cannot verify signed releases"
            }
            VerifyError::MalformedKey => "the release public key is malformed",
            VerifyError::MalformedSignature => "the release signature is malformed",
            VerifyError::BadSignature => {
                "the release signature does not match (tampered or unsigned build); refusing it"
            }
        })
    }
}

impl std::error::Error for VerifyError {}

/// A 32-byte Ed25519 secret seed. Never printed; wiped when dropped.
pub struct SecretKey([u8; 32]);

impl SecretKey {
    /// A fresh key from the operating system's random source.
    pub fn generate() -> Result<SecretKey, String> {
        let mut seed = [0u8; 32];
        getrandom::getrandom(&mut seed).map_err(|e| format!("no system randomness ({e})"))?;
        Ok(SecretKey(seed))
    }

    /// Parse 64 hex digits (surrounding whitespace ignored). The error never quotes the
    /// input.
    pub fn from_hex(text: &str) -> Result<SecretKey, String> {
        parse_hex_32(text.trim())
            .map(SecretKey)
            .ok_or_else(|| "the release signing key must be exactly 64 hex digits".to_string())
    }

    /// The secret as 64 hex digits, for writing the key file only.
    pub fn to_hex(&self) -> String {
        hex(&self.0)
    }

    /// The matching public key.
    pub fn public_key(&self) -> [u8; 32] {
        SigningKey::from_bytes(&self.0).verifying_key().to_bytes()
    }

    /// Sign a 32-byte SHA-256 digest: the signature as 128 hex digits.
    pub fn sign_digest(&self, digest: &[u8; 32]) -> String {
        let key = SigningKey::from_bytes(&self.0);
        hex(&key.sign(&signing_message(digest)).to_bytes())
    }

    /// Sign in-memory bytes (a manifest).
    pub fn sign_bytes(&self, bytes: &[u8]) -> String {
        self.sign_digest(&sha256(bytes))
    }
}

impl Drop for SecretKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl std::fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretKey(<redacted>)")
    }
}

/// The baked release public key, or `None` in a development build.
pub fn baked_public_key() -> Option<[u8; 32]> {
    parse_hex_32(RELEASE_PUBLIC_KEY_HEX)
}

/// Whether this build can verify signed releases (a public key was baked in).
pub fn signing_enabled() -> bool {
    baked_public_key().is_some()
}

/// Parse a public key given as 64 hex digits.
pub fn parse_public_key(text: &str) -> Result<[u8; 32], VerifyError> {
    let bytes = parse_hex_32(text.trim()).ok_or(VerifyError::MalformedKey)?;
    VerifyingKey::from_bytes(&bytes).map_err(|_| VerifyError::MalformedKey)?;
    Ok(bytes)
}

/// `SIGNING_DOMAIN || digest`.
pub fn signing_message(digest: &[u8; 32]) -> Vec<u8> {
    let mut msg = Vec::with_capacity(SIGNING_DOMAIN.len() + 32);
    msg.extend_from_slice(SIGNING_DOMAIN);
    msg.extend_from_slice(digest);
    msg
}

/// Check a signature (`sig_text`, 128 hex digits) of a SHA-256 `digest` against `public_key`.
/// Strict verification: malleable or small-order signatures are refused too.
pub fn verify_digest(public_key: &[u8; 32], digest: &[u8; 32], sig_text: &str) -> Result<(), VerifyError> {
    let key = VerifyingKey::from_bytes(public_key).map_err(|_| VerifyError::MalformedKey)?;
    let sig_bytes = parse_hex_64(sig_text.trim()).ok_or(VerifyError::MalformedSignature)?;
    let sig = Signature::from_bytes(&sig_bytes);
    key.verify_strict(&signing_message(digest), &sig)
        .map_err(|_| VerifyError::BadSignature)
}

/// Check a signature of in-memory bytes (a manifest).
pub fn verify_bytes(public_key: &[u8; 32], bytes: &[u8], sig_text: &str) -> Result<(), VerifyError> {
    verify_digest(public_key, &sha256(bytes), sig_text)
}

/// Check a signature of in-memory bytes against the baked key.
pub fn verify_bytes_with_baked_key(bytes: &[u8], sig_text: &str) -> Result<(), VerifyError> {
    let key = baked_public_key().ok_or(VerifyError::NoPublicKey)?;
    verify_bytes(&key, bytes, sig_text)
}

/// SHA-256 of in-memory bytes.
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// SHA-256 of a file, streamed.
pub fn sha256_file(path: &Path) -> io::Result<[u8; 32]> {
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().into())
}

/// Lower-case hex.
pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(char::from(DIGITS[usize::from(b >> 4)]));
        s.push(char::from(DIGITS[usize::from(b & 0x0f)]));
    }
    s
}

fn parse_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let raw = text.as_bytes();
    if raw.len() != N * 2 {
        return None;
    }
    let nibble = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    };
    let mut out = [0u8; N];
    for (i, [hi, lo]) in raw.as_chunks::<2>().0.iter().enumerate() {
        out[i] = (nibble(*hi)? << 4) | nibble(*lo)?;
    }
    Some(out)
}

/// 64 hex digits to 32 bytes.
pub fn parse_hex_32(text: &str) -> Option<[u8; 32]> {
    parse_hex::<32>(text)
}

/// 128 hex digits to 64 bytes.
pub fn parse_hex_64(text: &str) -> Option<[u8; 64]> {
    parse_hex::<64>(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed_key() -> SecretKey {
        SecretKey::from_hex(&"42".repeat(32)).unwrap()
    }

    #[test]
    fn valid_signature_passes() {
        let key = fixed_key();
        let binary: Vec<u8> = (0..100_000u32).map(|i| (i % 253) as u8).collect();
        let sig = key.sign_bytes(&binary);
        assert_eq!(sig.len(), 128);
        assert_eq!(verify_bytes(&key.public_key(), &binary, &sig), Ok(()));
        // Whitespace and a trailing newline in a .sig file are fine.
        assert_eq!(verify_bytes(&key.public_key(), &binary, &format!("  {sig}\n")), Ok(()));
    }

    #[test]
    fn one_byte_tampered_binary_fails_hard() {
        let key = fixed_key();
        let binary: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
        let sig = key.sign_bytes(&binary);
        for index in [0, 1, 4_096, binary.len() / 2, binary.len() - 1] {
            let mut tampered = binary.clone();
            tampered[index] ^= 0x01;
            assert_eq!(
                verify_bytes(&key.public_key(), &tampered, &sig),
                Err(VerifyError::BadSignature),
                "byte {index}"
            );
        }
        // One appended or dropped byte fails too.
        let mut longer = binary.clone();
        longer.push(0);
        assert_eq!(verify_bytes(&key.public_key(), &longer, &sig), Err(VerifyError::BadSignature));
        assert_eq!(
            verify_bytes(&key.public_key(), &binary[..binary.len() - 1], &sig),
            Err(VerifyError::BadSignature)
        );
    }

    #[test]
    fn tampered_signature_or_foreign_key_fails() {
        let key = fixed_key();
        let other = SecretKey::from_hex(&"07".repeat(32)).unwrap();
        let data = b"manifest bytes";
        let sig = key.sign_bytes(data);
        assert_eq!(verify_bytes(&other.public_key(), data, &sig), Err(VerifyError::BadSignature));
        let mut flipped = sig.clone().into_bytes();
        flipped[10] = if flipped[10] == b'0' { b'1' } else { b'0' };
        let flipped = String::from_utf8(flipped).unwrap();
        assert_eq!(verify_bytes(&key.public_key(), data, &flipped), Err(VerifyError::BadSignature));
        assert_eq!(verify_bytes(&key.public_key(), data, "abc"), Err(VerifyError::MalformedSignature));
        assert_eq!(verify_bytes(&key.public_key(), data, &"zz".repeat(64)), Err(VerifyError::MalformedSignature));
    }

    #[test]
    fn signatures_are_domain_separated() {
        // A plain Ed25519 signature of the raw digest (no domain) must not verify.
        let key = fixed_key();
        let data = b"release";
        let raw = SigningKey::from_bytes(&key.0).sign(&sha256(data)).to_bytes();
        assert_eq!(verify_bytes(&key.public_key(), data, &hex(&raw)), Err(VerifyError::BadSignature));
    }

    #[test]
    fn generated_keys_differ_and_round_trip_through_hex() {
        let a = SecretKey::generate().unwrap();
        let b = SecretKey::generate().unwrap();
        assert_ne!(a.public_key(), b.public_key());
        let again = SecretKey::from_hex(&a.to_hex()).unwrap();
        assert_eq!(again.public_key(), a.public_key());
        assert_eq!(parse_public_key(&hex(&a.public_key())), Ok(a.public_key()));
    }

    #[test]
    fn key_errors_and_debug_never_show_the_secret() {
        let secret = "ab".repeat(32);
        let key = SecretKey::from_hex(&secret).unwrap();
        assert!(!format!("{key:?}").contains("abab"));
        let err = SecretKey::from_hex(&format!("{secret}00")).unwrap_err();
        assert!(!err.contains("abab"), "{err}");
        assert!(SecretKey::from_hex("not hex").is_err());
        assert_eq!(parse_public_key("12"), Err(VerifyError::MalformedKey));
    }

    #[test]
    fn baked_key_slot_is_empty_or_valid() {
        // Development builds bake nothing; a release build bakes a valid key.
        match baked_public_key() {
            None => {
                assert!(RELEASE_PUBLIC_KEY_HEX.is_empty() || parse_hex_32(RELEASE_PUBLIC_KEY_HEX).is_none());
                assert!(!signing_enabled());
                assert_eq!(verify_bytes_with_baked_key(b"x", &"00".repeat(64)), Err(VerifyError::NoPublicKey));
            }
            Some(key) => {
                assert_eq!(hex(&key), RELEASE_PUBLIC_KEY_HEX);
                assert!(signing_enabled());
            }
        }
    }

    #[test]
    fn file_digest_matches_memory_digest() {
        let dir = std::env::temp_dir().join(format!("poz2-release-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bin");
        let data: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 256) as u8).collect();
        std::fs::write(&path, &data).unwrap();
        assert_eq!(sha256_file(&path).unwrap(), sha256(&data));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn hex_round_trips() {
        assert_eq!(hex(&[0x00, 0xab, 0xff]), "00abff");
        assert_eq!(parse_hex_32(&"aB".repeat(32)), Some([0xab; 32]));
        assert_eq!(parse_hex_32("ab"), None);
    }
}
