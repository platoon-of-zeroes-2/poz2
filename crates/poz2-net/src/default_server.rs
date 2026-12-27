//! The server a build offers first.
//!
//! That is the public POZ2 server ([`DEFAULT_SERVER`]). Whoever builds their own release names
//! another one with the environment variable `POZ2_DEFAULT_SERVER` (`host:port`), or none at all
//! with `POZ2_DEFAULT_SERVER=none`.

/// The project's public server, offered unless the build names another.
pub const DEFAULT_SERVER: &str = "play.poz2.org:7477";

/// The address this build offers, or `None` when it was built with `POZ2_DEFAULT_SERVER=none`.
pub fn default_server_addr() -> Option<&'static str> {
    baked(option_env!("POZ2_DEFAULT_SERVER"))
}

fn baked(addr: Option<&'static str>) -> Option<&'static str> {
    match addr.map(str::trim).filter(|addr| !addr.is_empty()) {
        None => Some(DEFAULT_SERVER),
        Some(off) if off.eq_ignore_ascii_case("none") => None,
        named => named,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_offers_the_public_server_unless_told_otherwise() {
        assert_eq!(baked(None), Some("play.poz2.org:7477"));
        assert_eq!(baked(Some("  ")), Some(DEFAULT_SERVER), "blank is unset");
        assert_eq!(baked(Some(" play.example.invalid:7777\n")), Some("play.example.invalid:7777"));
        assert_eq!(baked(Some("none")), None);
        assert_eq!(baked(Some(" NONE ")), None);
        assert_eq!(default_server_addr(), baked(option_env!("POZ2_DEFAULT_SERVER")));
    }
}
