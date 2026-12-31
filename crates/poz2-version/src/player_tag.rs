//! `Name#1234`: how players who share a display name are told apart.
//!
//! A display name belongs to nobody alone. What a player *is* is their Ed25519 key, and the
//! **tag** is a short number made from it: four decimal digits, `0000` to `9999`, as other
//! games write them. It is the player ID (the first 8 bytes of the raw key's SHA-256, read as
//! one big-endian number) modulo 10,000. So everybody who knows a player's key or public player
//! ID gets the same tag, nothing has to be stored or handed out, and it never changes with the
//! name.
//!
//! Four digits are for people to read and type. They are no proof of anything: one in ten
//! thousand keys has the same tag, and somebody with patience can make a key with a given one.
//! Where even the tags are equal, the full player ID takes the tag's place
//! (`Name#66687aadf862bd77`), and every lookup takes that form as well. Whatever has to be safe
//! goes by the key.
//!
//! A name may contain a `#` itself, so only the last one can begin a tag, and only when a whole
//! tag follows it: `C#dev`, `#1 Fan` and `Ann#12` are plain names.

use crate::release::{hex, parse_hex_32, sha256};

/// Digits of a tag.
pub const PLAYER_TAG_DIGITS: usize = 4;
/// Hex digits of a player ID.
pub const PLAYER_ID_DIGITS: usize = 16;
/// The most a tag, short or long, adds to a name, in characters.
pub const MAX_TAG_CHARS: usize = 1 + PLAYER_ID_DIGITS;

/// The public player ID of a key (64 hex digits): the first 8 bytes of its SHA-256, in hex.
/// `None` when that is no key.
pub fn player_id_from_pubkey(pubkey_hex: &str) -> Option<String> {
    Some(hex(&sha256(&parse_hex_32(pubkey_hex.trim())?)[..PLAYER_ID_DIGITS / 2]))
}

/// The four digits of the player with this public player ID (16 hex digits).
pub fn discriminator_from_player_id(player_id: &str) -> Option<String> {
    let id = player_id.trim();
    let whole = id.len() == PLAYER_ID_DIGITS && id.bytes().all(|b| b.is_ascii_hexdigit());
    let number = u64::from_str_radix(id, 16).ok().filter(|_| whole)?;
    Some(format!("{:04}", number % 10_000))
}

/// The four digits of the player with this key (64 hex digits).
pub fn discriminator_from_pubkey(pubkey_hex: &str) -> Option<String> {
    discriminator_from_player_id(&player_id_from_pubkey(pubkey_hex)?)
}

/// `Name#1234`, or the bare name when `pubkey_hex` is no key.
pub fn format_tag(name: &str, pubkey_hex: &str) -> String {
    let name = name.trim();
    discriminator_from_pubkey(pubkey_hex).map_or_else(|| name.to_string(), |tag| format!("{name}#{tag}"))
}

/// The name and the tag of `Name#1234` or `Name#<player ID>`, the tag in lower case. Blanks
/// around either do not count. `None` for a plain name, also for one with a `#` in it.
pub fn split_tag(text: &str) -> Option<(&str, String)> {
    let (name, tag) = text.rsplit_once('#')?;
    let (name, tag) = (name.trim(), tag.trim());
    let short = tag.len() == PLAYER_TAG_DIGITS && tag.bytes().all(|b| b.is_ascii_digit());
    let long = tag.len() == PLAYER_ID_DIGITS && tag.bytes().all(|b| b.is_ascii_hexdigit());
    (!name.is_empty() && (short || long)).then(|| (name, tag.to_ascii_lowercase()))
}

/// Whether `tag`, as [`split_tag`] returns it, is that of the player with this key.
pub fn tag_is_of(tag: &str, pubkey_hex: &str) -> bool {
    let Some(id) = player_id_from_pubkey(pubkey_hex) else {
        return false;
    };
    tag.eq_ignore_ascii_case(&id) || discriminator_from_player_id(&id).as_deref() == Some(tag)
}

/// Whether two display names read the same: without case and outer blanks.
pub fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// The names of `players`, `(name, key)` each, as a list of them all can show them: plain where
/// nobody else in the list has the name, `Name#1234` where somebody has, and with the player ID
/// where even the tags are the same. One player may be in it more than once. Whoever has no key
/// has no tag.
pub fn tell_apart(players: &[(&str, Option<&str>)]) -> Vec<String> {
    let same_key = |a: Option<&str>, b: Option<&str>| match (a, b) {
        (Some(a), Some(b)) => a.trim().eq_ignore_ascii_case(b.trim()),
        (None, None) => true,
        _ => false,
    };
    let shown = |&(name, key): &(&str, Option<&str>)| {
        let others = || players.iter().filter(move |other| same_name(other.0, name) && !same_key(other.1, key));
        tag_among(name, key, others().next().is_some(), others().filter_map(|other| other.1))
    };
    players.iter().map(shown).collect()
}

/// [`tell_apart`] for one player: `shared` says that somebody else has the name, `others` are the
/// keys of those. A name that already reads like a tagged one always gets the player's own tag:
/// otherwise anybody could pass for `Ann#1234` by taking just that for a name.
pub fn tag_among<'a>(name: &str, key: Option<&str>, shared: bool, others: impl IntoIterator<Item = &'a str>) -> String {
    let Some((key, id)) = key.filter(|_| shared || split_tag(name).is_some()).and_then(|k| Some((k, player_id_from_pubkey(k)?)))
    else {
        return name.trim().to_string();
    };
    let tag = discriminator_from_pubkey(key);
    let twin = others.into_iter().any(|other| player_id_from_pubkey(other).is_some_and(|o| o != id && discriminator_from_player_id(&o) == tag));
    if twin { format!("{}#{id}", name.trim()) } else { format_tag(name, key) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(n: u32) -> String {
        format!("{n:064x}")
    }

    /// Two keys with one tag.
    fn twins() -> (String, String) {
        let mut seen = std::collections::HashMap::new();
        (0..)
            .find_map(|n| seen.insert(discriminator_from_pubkey(&key(n)).unwrap(), n).map(|was| (key(was), key(n))))
            .unwrap()
    }

    #[test]
    fn a_tag_is_the_same_wherever_it_is_made() {
        // SHA-256 of 32 zero bytes begins 66687aadf862bd77, which is 7379282877061709175.
        assert_eq!(player_id_from_pubkey(&key(0)).as_deref(), Some("66687aadf862bd77"));
        assert_eq!(discriminator_from_pubkey(&key(0)).as_deref(), Some("9175"));
        assert_eq!(discriminator_from_player_id(" 66687AADF862BD77 "), discriminator_from_pubkey(&key(0)));
        let upper = "AB".repeat(32);
        assert_eq!(discriminator_from_pubkey(&upper), discriminator_from_pubkey(&upper.to_lowercase()));
        assert_eq!(discriminator_from_player_id("0000000000000007").as_deref(), Some("0007"), "always four digits");
        for n in 0..200 {
            let tag = discriminator_from_pubkey(&key(n)).unwrap();
            assert!(tag.len() == 4 && tag.bytes().all(|b| b.is_ascii_digit()), "{tag}");
            assert_eq!(split_tag(&format_tag(" Ann ", &key(n))), Some(("Ann", tag.clone())));
            assert!(tag_is_of(&tag, &key(n)) && tag_is_of(&player_id_from_pubkey(&key(n)).unwrap(), &key(n)));
        }
        for bad in ["", "abc", &"g".repeat(64), &"é".repeat(32)] {
            assert_eq!(discriminator_from_pubkey(bad), None, "{bad}");
            assert_eq!(format_tag("Ann", bad), "Ann");
            assert!(!tag_is_of("0000", bad));
        }
        for bad in ["", "+6687aadf862bd77", "66687aadf862bd7", "66687aadf862bd77a"] {
            assert_eq!(discriminator_from_player_id(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_a_whole_tag_after_the_last_hash_is_one() {
        for (text, name, tag) in [
            ("Ann#0042", "Ann", "0042"),
            ("  aNN # 0042 ", "aNN", "0042"),
            ("C#dev#1234", "C#dev", "1234"),
            ("#1 Fan#0001", "#1 Fan", "0001"),
            ("Ann#1234#9876", "Ann#1234", "9876"),
            ("Ann#66687AADF862BD77", "Ann", "66687aadf862bd77"),
        ] {
            assert_eq!(split_tag(text), Some((name, tag.to_string())), "{text}");
        }
        for plain in [
            "Ann", "", "#", "#1234", "  #1234", "Ann#", "Ann#123", "Ann#12345", "Ann#12a4", "Ann#+123", "Ann#1 23", "C#dev",
            "Ann#１２３４", "Ann#66687aadf862bd7g",
        ] {
            assert_eq!(split_tag(plain), None, "{plain}");
        }
    }

    #[test]
    fn names_get_a_tag_only_where_they_need_one() {
        let (a, b, c) = (key(1), key(2), key(3));
        let tag = |name: &str, key: &str| format_tag(name, key);
        assert_eq!(
            tell_apart(&[("Ann", Some(&a)), ("bo", Some(&b)), (" ANN", Some(&c)), ("Ann", Some(&a.to_uppercase()))]),
            [tag("Ann", &a), "bo".into(), tag("ANN", &c), tag("Ann", &a)]
        );
        assert_eq!(tell_apart(&[("Ann", Some(&a)), ("Ann", Some(&a))]), ["Ann", "Ann"], "one player twice");
        assert_eq!(tell_apart(&[("Ann", Some(&a)), ("Ann", None)]), [tag("Ann", &a), "Ann".into()], "no key, no tag");
        // Nobody passes for somebody else's tag.
        let fake = tag("Ann", &a);
        assert_eq!(tell_apart(&[(&fake, Some(&b))]), [tag(&fake, &b)]);

        let (one, other) = twins();
        let id = |key: &str| player_id_from_pubkey(key).unwrap();
        assert_eq!(
            tell_apart(&[("Ann", Some(&one)), ("Ann", Some(&other))]),
            [format!("Ann#{}", id(&one)), format!("Ann#{}", id(&other))]
        );
    }
}
