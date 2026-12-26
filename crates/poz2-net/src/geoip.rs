//! Which country a player connects from, for the flag on their card.
//!
//! The operator of a server may give it a CSV file of IPv4 ranges (`--geoip-csv`). Without one
//! no country is known. The address itself never leaves the server: a lookup returns the
//! two-letter code and nothing else is kept.

use std::fmt;
use std::fs;
use std::net::{IpAddr, Ipv4Addr};
use std::path::Path;

use anyhow::Context;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Range {
    first: u32,
    last: u32,
    country: [u8; 2],
}

/// IPv4 ranges with their countries. The ranges of a file must not overlap.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct GeoIp {
    ranges: Vec<Range>,
}

impl fmt::Debug for GeoIp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "GeoIp({} ranges)", self.ranges.len())
    }
}

impl GeoIp {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        let table = Self::parse(&text);
        anyhow::ensure!(!table.is_empty(), "{} holds no IPv4 country ranges", path.display());
        Ok(table)
    }

    /// Read `network/bits,CC` and `first,last,CC` rows, where an address is dotted or a plain
    /// number and further columns are ignored. Other rows (headers, IPv6, comments) are skipped.
    pub fn parse(text: &str) -> Self {
        let mut ranges: Vec<Range> = text.lines().filter_map(parse_row).collect();
        ranges.sort_by_key(|range| range.first);
        Self { ranges }
    }

    pub fn len(&self) -> usize {
        self.ranges.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    /// The ISO 3166 code of `ip`, such as `"DE"`. `None` for private and local addresses, for
    /// real IPv6 ones and for whatever the table does not cover.
    pub fn country(&self, ip: IpAddr) -> Option<String> {
        let ip = match ip {
            IpAddr::V4(ip) => ip,
            IpAddr::V6(ip) => ip.to_ipv4_mapped()?,
        };
        if ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() || ip.is_broadcast() {
            return None;
        }
        let ip = u32::from(ip);
        let after = self.ranges.partition_point(|range| range.first <= ip);
        let range = self.ranges[..after].last().filter(|range| ip <= range.last)?;
        Some(range.country.iter().map(|&b| char::from(b)).collect())
    }
}

fn parse_row(line: &str) -> Option<Range> {
    let mut cells = line.split(',').map(|cell| cell.trim().trim_matches('"').trim());
    let start = cells.next()?;
    let (first, last) = match start.split_once('/') {
        Some((net, bits)) => {
            let bits: u32 = bits.parse().ok().filter(|bits| *bits <= 32)?;
            let hosts = u32::MAX.checked_shr(bits).unwrap_or(0);
            let first = parse_addr(net)? & !hosts;
            (first, first | hosts)
        }
        None => (parse_addr(start)?, parse_addr(cells.next()?)?),
    };
    let country = country_code(cells.next()?)?;
    (first <= last).then_some(Range { first, last, country })
}

fn parse_addr(text: &str) -> Option<u32> {
    text.parse::<Ipv4Addr>().map(u32::from).or_else(|_| text.parse()).ok()
}

/// `"ZZ"` is what the tables call an unknown country.
fn country_code(text: &str) -> Option<[u8; 2]> {
    let code: [u8; 2] = text.as_bytes().try_into().ok()?;
    let code = code.map(|b| b.to_ascii_uppercase());
    (code.iter().all(u8::is_ascii_uppercase) && &code != b"ZZ").then_some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn country(table: &GeoIp, ip: &str) -> Option<String> {
        table.country(ip.parse().unwrap())
    }

    #[test]
    fn both_row_formats_resolve_and_everything_else_is_unknown() {
        // The documentation networks stand in for real ones.
        let table = GeoIp::parse(
            "start,end,country\n\
             # a comment\n\
             198.51.100.0/25,us,North America\n\
             \"203.0.113.0\",\"203.0.113.127\",\"DE\"\n\
             3221225984,3221226239,PL\n\
             2001:db8::/32,FR\n\
             198.51.100.128/33,GB\n\
             203.0.113.200,203.0.113.100,GB\n\
             203.0.113.128/25,ZZ\n\
             10.0.0.0/8,US\n",
        );
        assert_eq!(table.len(), 4);
        assert_eq!(country(&table, "198.51.100.0").as_deref(), Some("US"));
        assert_eq!(country(&table, "198.51.100.127").as_deref(), Some("US"));
        assert_eq!(country(&table, "198.51.100.128"), None);
        assert_eq!(country(&table, "203.0.113.127").as_deref(), Some("DE"));
        assert_eq!(country(&table, "203.0.113.128"), None);
        assert_eq!(country(&table, "192.0.2.77").as_deref(), Some("PL"));
        assert_eq!(country(&table, "::ffff:192.0.2.77").as_deref(), Some("PL"));
        for unknown in ["10.1.2.3", "127.0.0.1", "0.0.0.0", "::1", "2001:db8::1", "192.0.1.255"] {
            assert_eq!(country(&table, unknown), None, "{unknown}");
        }
        assert_eq!(country(&GeoIp::default(), "192.0.2.77"), None);
        assert_eq!(GeoIp::parse("0.0.0.0/0,US").country("192.0.2.1".parse().unwrap()).as_deref(), Some("US"));
    }

    #[test]
    fn a_file_without_ranges_is_an_error() {
        let path = std::env::temp_dir().join(format!("poz2-geoip-{}.csv", std::process::id()));
        fs::write(&path, "nothing here\n").unwrap();
        assert!(GeoIp::load(&path).is_err());
        fs::write(&path, "192.0.2.0/24,PL\n").unwrap();
        assert_eq!(GeoIp::load(&path).unwrap().len(), 1);
        let _ = fs::remove_file(&path);
        assert!(GeoIp::load(&path).is_err());
    }
}
