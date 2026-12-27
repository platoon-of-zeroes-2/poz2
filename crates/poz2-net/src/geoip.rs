//! Which country a player connects from, for the flag on their card.
//!
//! The operator of a server may give it a CSV file of address ranges (`--geoip-csv`), such as
//! DB-IP's free "IP to Country Lite" with its `first,last,CC` rows for IPv4 and IPv6. Without one
//! no country is known. The address itself never leaves the server: a lookup returns the
//! two-letter code and nothing else is kept.

use std::fmt;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;

use anyhow::Context;

/// Addresses `first..=last` as numbers: `u32` for IPv4, `u128` for IPv6.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Range<A> {
    first: A,
    last: A,
    country: [u8; 2],
}

/// IPv4 and IPv6 ranges with their countries. The ranges of a file must not overlap.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct GeoIp {
    v4: Vec<Range<u32>>,
    v6: Vec<Range<u128>>,
}

impl fmt::Debug for GeoIp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "GeoIp({} IPv4 and {} IPv6 ranges)", self.v4.len(), self.v6.len())
    }
}

impl GeoIp {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        let table = Self::parse(&text);
        anyhow::ensure!(!table.is_empty(), "{} holds no country ranges", path.display());
        Ok(table)
    }

    /// Read `network/bits,CC` and `first,last,CC` rows, with or without quotes. An address is
    /// written the usual way, an IPv4 one also as a plain number. Further columns are ignored,
    /// and so are other rows (headers, comments, unknown countries).
    pub fn parse(text: &str) -> Self {
        let mut table = Self::default();
        for line in text.trim_start_matches('\u{feff}').lines() {
            let Some((first, last, country)) = parse_row(line) else {
                continue;
            };
            match (first, last) {
                (IpAddr::V4(first), IpAddr::V4(last)) if first <= last => {
                    table.v4.push(Range { first: first.into(), last: last.into(), country });
                }
                (IpAddr::V6(first), IpAddr::V6(last)) if first <= last => {
                    table.v6.push(Range { first: first.into(), last: last.into(), country });
                }
                _ => {}
            }
        }
        table.v4.sort_by_key(|range| range.first);
        table.v6.sort_by_key(|range| range.first);
        table
    }

    pub fn len(&self) -> usize {
        self.v4.len() + self.v6.len()
    }

    pub fn is_empty(&self) -> bool {
        self.v4.is_empty() && self.v6.is_empty()
    }

    /// The ISO 3166 code of `ip`, such as `"DE"`. `None` for private and local addresses and for
    /// whatever the table does not cover. An IPv4 address in IPv6 clothes (`::ffff:192.0.2.1`,
    /// what a server listening on both sees) counts as IPv4.
    pub fn country(&self, ip: IpAddr) -> Option<String> {
        let country = match ip.to_canonical() {
            IpAddr::V4(ip) => {
                let local = ip.is_private()
                    || ip.is_loopback()
                    || ip.is_link_local()
                    || ip.is_unspecified()
                    || ip.is_broadcast();
                if local { None } else { find(&self.v4, ip.into()) }
            }
            IpAddr::V6(ip) => {
                let local = ip.is_unique_local() || ip.is_loopback() || ip.is_unicast_link_local() || ip.is_unspecified();
                if local { None } else { find(&self.v6, ip.into()) }
            }
        }?;
        Some(country.iter().map(|&b| char::from(b)).collect())
    }
}

/// The country of `ip` in ranges sorted by their first address.
fn find<A: Copy + Ord>(ranges: &[Range<A>], ip: A) -> Option<[u8; 2]> {
    let after = ranges.partition_point(|range| range.first <= ip);
    ranges[..after].last().filter(|range| ip <= range.last).map(|range| range.country)
}

fn parse_row(line: &str) -> Option<(IpAddr, IpAddr, [u8; 2])> {
    let mut cells = line.split(',').map(|cell| cell.trim().trim_matches('"').trim());
    let start = cells.next()?;
    let (first, last) = match start.split_once('/') {
        Some((net, bits)) => network(parse_addr(net)?, bits.parse().ok()?)?,
        None => (parse_addr(start)?, parse_addr(cells.next()?)?),
    };
    Some((first, last, country_code(cells.next()?)?))
}

/// The first and last address of `net/bits`.
fn network(net: IpAddr, bits: u32) -> Option<(IpAddr, IpAddr)> {
    match net {
        IpAddr::V4(net) if bits <= 32 => {
            let hosts = u32::MAX.checked_shr(bits).unwrap_or(0);
            let first = u32::from(net) & !hosts;
            Some((Ipv4Addr::from(first).into(), Ipv4Addr::from(first | hosts).into()))
        }
        IpAddr::V6(net) if bits <= 128 => {
            let hosts = u128::MAX.checked_shr(bits).unwrap_or(0);
            let first = u128::from(net) & !hosts;
            Some((Ipv6Addr::from(first).into(), Ipv6Addr::from(first | hosts).into()))
        }
        _ => None,
    }
}

fn parse_addr(text: &str) -> Option<IpAddr> {
    text.parse().ok().or_else(|| text.parse::<u32>().ok().map(|n| Ipv4Addr::from(n).into()))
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
             2001:db8::/129,GB\n\
             192.0.2.0,2001:db8::1,GB\n\
             203.0.113.200,203.0.113.100,GB\n\
             203.0.113.128/25,ZZ\n\
             10.0.0.0/8,US\n",
        );
        assert_eq!(table.len(), 5);
        assert_eq!(country(&table, "198.51.100.0").as_deref(), Some("US"));
        assert_eq!(country(&table, "198.51.100.127").as_deref(), Some("US"));
        assert_eq!(country(&table, "198.51.100.128"), None);
        assert_eq!(country(&table, "203.0.113.127").as_deref(), Some("DE"));
        assert_eq!(country(&table, "203.0.113.128"), None);
        assert_eq!(country(&table, "192.0.2.77").as_deref(), Some("PL"));
        assert_eq!(country(&table, "::ffff:192.0.2.77").as_deref(), Some("PL"));
        for unknown in ["10.1.2.3", "127.0.0.1", "0.0.0.0", "::1", "::", "fe80::1", "fd00::1", "2001:db9::1", "192.0.1.255"] {
            assert_eq!(country(&table, unknown), None, "{unknown}");
        }
        assert_eq!(country(&table, "2001:db8:ffff::1").as_deref(), Some("FR"));
        assert_eq!(country(&GeoIp::default(), "192.0.2.77"), None);
        assert_eq!(country(&GeoIp::parse("::/0,US"), "2001:db8::1").as_deref(), Some("US"));
        assert_eq!(country(&GeoIp::parse("::/0,US"), "::ffff:192.0.2.1"), None, "that is an IPv4 address");
        assert_eq!(GeoIp::parse("0.0.0.0/0,US").country("192.0.2.1".parse().unwrap()).as_deref(), Some("US"));
    }

    /// The layout of DB-IP's `dbip-country-lite-<year>-<month>.csv`: no header, IPv4 first, then
    /// IPv6, unknown parts as `ZZ`. The documentation networks stand in for real ones.
    #[test]
    fn a_db_ip_lite_file_resolves_ipv4_and_ipv6() {
        let plain = "0.0.0.0,0.255.255.255,ZZ\n\
                     192.0.2.0,192.0.2.255,AU\n\
                     198.51.100.0,198.51.100.63,CN\n\
                     198.51.100.64,198.51.100.255,JP\n\
                     203.0.113.0,203.0.113.255,ZZ\n\
                     ::,2001:db7:ffff:ffff:ffff:ffff:ffff:ffff,ZZ\n\
                     2001:db8::,2001:db8:0:ffff:ffff:ffff:ffff:ffff,NL\n\
                     2001:db8:1::,2001:db8:1:ffff:ffff:ffff:ffff:ffff,SE\n\
                     2001:db8:2::,ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff,ZZ\n";
        let quoted: String = plain.lines().map(|row| format!("\"{}\"\r\n", row.replace(',', "\",\""))).collect();
        let quoted = format!("\u{feff}\"ip_start\",\"ip_end\",\"country\"\r\n{quoted}");
        for (what, text) in [("plain", plain), ("quoted, with a header and Windows line ends", &quoted)] {
            let table = GeoIp::parse(text);
            assert_eq!((table.v4.len(), table.v6.len()), (3, 2), "{what}");
            for (ip, expected) in [
                ("192.0.2.0", Some("AU")),
                ("198.51.100.63", Some("CN")),
                ("198.51.100.64", Some("JP")),
                ("::ffff:198.51.100.200", Some("JP")),
                ("203.0.113.9", None),
                ("2001:db8::", Some("NL")),
                ("2001:db8:0:ffff:ffff:ffff:ffff:ffff", Some("NL")),
                ("2001:db8:1::25", Some("SE")),
                ("2001:db8:2::", None),
                ("2001:db7::1", None),
            ] {
                assert_eq!(country(&table, ip).as_deref(), expected, "{what}: {ip}");
            }
        }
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
