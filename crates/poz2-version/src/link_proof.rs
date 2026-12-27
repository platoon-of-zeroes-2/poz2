//! Proof that whoever opens the website's `/link` page holds the player key in it.
//!
//! A public key is no secret, so a link with one in it says nothing about who made it. The game
//! therefore signs [`link_proof_message`] with its player key and puts the time and the
//! signature beside the key: `/link?pubkey=<64 hex>&ts=<unix seconds>&sig=<128 hex>`. The
//! website checks them with [`verify_link_proof`]. Client and website share this one format.
//!
//! The message starts with its own domain (`poz2-link-v1:`), so the signature is good for
//! nothing else the key signs, and nothing else is good for a link.

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};

use crate::release::{hex, parse_hex_32, parse_hex_64};

/// How far a proof's time may be from the checking clock, either way: 15 minutes.
pub const LINK_PROOF_MAX_SKEW_SECS: u64 = 900;

/// What a link proof signs: `poz2-link-v1:<public key, lower-case hex>:<unix seconds>`.
pub fn link_proof_message(pubkey_hex: &str, unix_secs: u64) -> String {
    format!("poz2-link-v1:{}:{unix_secs}", pubkey_hex.to_ascii_lowercase())
}

/// Why a link proof does not hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkProofError {
    /// The public key is not 64 hex digits, or no Ed25519 key.
    MalformedKey,
    /// The signature is not 128 hex digits.
    MalformedSignature,
    /// Signed more than [`LINK_PROOF_MAX_SKEW_SECS`] ago, or as far in the future.
    OutOfDate,
    /// Not made by this key for this time.
    BadSignature,
}

impl std::fmt::Display for LinkProofError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            LinkProofError::MalformedKey => "the player key is malformed",
            LinkProofError::MalformedSignature => "the key signature is malformed",
            LinkProofError::OutOfDate => "the key signature is too old, or the clock of the computer that made it is wrong",
            LinkProofError::BadSignature => "the key signature was not made by this player key",
        })
    }
}

impl std::error::Error for LinkProofError {}

/// Sign a link made at `unix_secs` with the 32-byte seed of a player key: 128 hex digits.
/// `poz2-net`'s `PlayerIdentity::sign_link_proof` does this for the game's own key.
pub fn sign_link_proof(seed: &[u8; 32], unix_secs: u64) -> String {
    let key = SigningKey::from_bytes(seed);
    let message = link_proof_message(&hex(key.verifying_key().as_bytes()), unix_secs);
    hex(&key.sign(message.as_bytes()).to_bytes())
}

/// Whether `sig_hex` proves that somebody with the key `pubkey_hex` made a link at `unix_secs`,
/// and lately enough by the clock `now_unix_secs`.
pub fn verify_link_proof(
    pubkey_hex: &str,
    unix_secs: u64,
    sig_hex: &str,
    now_unix_secs: u64,
) -> Result<(), LinkProofError> {
    let key = parse_hex_32(pubkey_hex)
        .and_then(|bytes| VerifyingKey::from_bytes(&bytes).ok())
        .ok_or(LinkProofError::MalformedKey)?;
    let sig = parse_hex_64(sig_hex).ok_or(LinkProofError::MalformedSignature)?;
    if now_unix_secs.abs_diff(unix_secs) > LINK_PROOF_MAX_SKEW_SECS {
        return Err(LinkProofError::OutOfDate);
    }
    key.verify_strict(link_proof_message(pubkey_hex, unix_secs).as_bytes(), &Signature::from_bytes(&sig))
        .map_err(|_| LinkProofError::BadSignature)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::release::SecretKey;

    const NOW: u64 = 1_798_300_000;

    fn pubkey(seed: &[u8; 32]) -> String {
        hex(&SecretKey::from_hex(&hex(seed)).unwrap().public_key())
    }

    #[test]
    fn the_message_has_one_form() {
        assert_eq!(link_proof_message(&"aB".repeat(32), 17), format!("poz2-link-v1:{}:17", "ab".repeat(32)));
    }

    #[test]
    fn a_fresh_proof_of_the_right_key_holds_and_nothing_else_does() {
        let (mine, other) = ([7u8; 32], [8u8; 32]);
        let key = pubkey(&mine);
        let sig = sign_link_proof(&mine, NOW);
        assert_eq!(sig.len(), 128);
        assert_eq!(verify_link_proof(&key, NOW, &sig, NOW), Ok(()));
        assert_eq!(verify_link_proof(&key.to_uppercase(), NOW, &sig.to_uppercase(), NOW), Ok(()));

        // Somebody else's signature, another key, another time.
        assert_eq!(verify_link_proof(&key, NOW, &sign_link_proof(&other, NOW), NOW), Err(LinkProofError::BadSignature));
        assert_eq!(verify_link_proof(&pubkey(&other), NOW, &sig, NOW), Err(LinkProofError::BadSignature));
        assert_eq!(verify_link_proof(&key, NOW + 1, &sig, NOW), Err(LinkProofError::BadSignature));
        // A release signature by the same key is no link proof.
        let release = SecretKey::from_hex(&hex(&mine)).unwrap().sign_bytes(link_proof_message(&key, NOW).as_bytes());
        assert_eq!(verify_link_proof(&key, NOW, &release, NOW), Err(LinkProofError::BadSignature));

        assert_eq!(verify_link_proof("12", NOW, &sig, NOW), Err(LinkProofError::MalformedKey));
        for bad in ["", &sig[2..], &"zz".repeat(64), &format!(" {sig}")] {
            assert_eq!(verify_link_proof(&key, NOW, bad, NOW), Err(LinkProofError::MalformedSignature), "{bad}");
        }
    }

    #[test]
    fn a_proof_is_good_for_fifteen_minutes_either_way() {
        let seed = [9u8; 32];
        let (key, sig) = (pubkey(&seed), sign_link_proof(&seed, NOW));
        for now in [NOW - 900, NOW + 900] {
            assert_eq!(verify_link_proof(&key, NOW, &sig, now), Ok(()));
        }
        for now in [0, NOW - 901, NOW + 901, u64::MAX] {
            assert_eq!(verify_link_proof(&key, NOW, &sig, now), Err(LinkProofError::OutOfDate), "{now}");
        }
    }
}
