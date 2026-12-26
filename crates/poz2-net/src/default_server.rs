//! The server a release build offers first.
//!
//! Whoever builds a release names it with the environment variable `POZ2_DEFAULT_SERVER`
//! (`host:port`). The source holds no address, so a build without it offers none.

/// The address baked in at build time, or `None` when none (or a blank one) was given.
pub fn default_server_addr() -> Option<&'static str> {
    baked(option_env!("POZ2_DEFAULT_SERVER"))
}

fn baked(addr: Option<&'static str>) -> Option<&'static str> {
    addr.map(str::trim).filter(|addr| !addr.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blank_address_counts_as_none() {
        assert_eq!(baked(None), None);
        assert_eq!(baked(Some("  ")), None);
        assert_eq!(baked(Some(" play.example.invalid:7777\n")), Some("play.example.invalid:7777"));
        assert_eq!(default_server_addr(), baked(option_env!("POZ2_DEFAULT_SERVER")));
    }
}
