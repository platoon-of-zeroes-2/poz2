//! What keeps one stranger from using up a server that is open to the internet: how many
//! connections one address may hold, and how fast one connection may ask for things.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The address a limit counts against. One IPv6 line holds a whole /64, so the limit covers the
/// network. `None` for this machine and the local network: they are no strangers, and behind a
/// tunnel or a proxy every player seems to come from there.
pub(crate) fn counted_address(ip: IpAddr) -> Option<IpAddr> {
    match ip.to_canonical() {
        IpAddr::V4(v4) => {
            let shared = v4.octets()[0] == 100 && v4.octets()[1] & 0xc0 == 64;
            let local = v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4 == Ipv4Addr::UNSPECIFIED;
            (!shared && !local).then_some(IpAddr::V4(v4))
        }
        IpAddr::V6(v6) => {
            let local = v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local() || v6.is_unspecified();
            (!local).then(|| Ipv6Addr::from_bits(v6.to_bits() & !u128::from(u64::MAX)).into())
        }
    }
}

/// Counts what is open per address. Clones share the count.
#[derive(Debug, Clone, Default)]
pub(crate) struct Crowd {
    inside: Arc<Mutex<BTreeMap<IpAddr, usize>>>,
}

/// One that is counted, for as long as it lives.
#[derive(Debug)]
pub(crate) struct Place {
    crowd: Crowd,
    ip: Option<IpAddr>,
}

impl Crowd {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<IpAddr, usize>> {
        self.inside.lock().unwrap_or_else(|err| err.into_inner())
    }

    /// Count one more from `ip`, unless `most` are there already (`0` sets no limit).
    pub(crate) fn enter(&self, ip: IpAddr, most: usize) -> Option<Place> {
        let ip = counted_address(ip);
        if let Some(ip) = ip {
            let mut inside = self.lock();
            let count = inside.entry(ip).or_default();
            if most > 0 && *count >= most {
                return None;
            }
            *count += 1;
        }
        Some(Place { crowd: self.clone(), ip })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let Some(ip) = self.ip else { return };
        let mut inside = self.crowd.lock();
        if let Some(count) = inside.get_mut(&ip) {
            *count -= 1;
            if *count == 0 {
                inside.remove(&ip);
            }
        }
    }
}

/// How often an address may do something in a stretch of time.
#[derive(Debug)]
pub(crate) struct Allowance {
    most: u32,
    window_ms: u64,
    /// When the address's stretch began, and what it did since.
    used: BTreeMap<IpAddr, (u64, u32)>,
}

impl Allowance {
    /// `most` times in a `window`; `0` sets no limit.
    pub(crate) fn new(most: u32, window: Duration) -> Self {
        Self { most, window_ms: window.as_millis() as u64, used: BTreeMap::new() }
    }

    /// Whether `ip` ([`counted_address`]) may do it once more at `now_ms`.
    pub(crate) fn allows(&mut self, ip: Option<IpAddr>, now_ms: u64) -> bool {
        self.used.retain(|_, (since, _)| now_ms.saturating_sub(*since) < self.window_ms);
        let times = ip.and_then(|ip| self.used.get(&ip)).map_or(0, |(_, times)| *times);
        self.most == 0 || times < self.most
    }

    /// `ip` has done it.
    pub(crate) fn spend(&mut self, ip: Option<IpAddr>, now_ms: u64) {
        if let Some(ip) = ip {
            self.used.entry(ip).or_insert((now_ms, 0)).1 += 1;
        }
    }
}

/// How fast a server listens to one connection. Nothing is refused or lost: the thread that
/// reads the connection waits before it reads on, and the sender's own line fills up.
#[derive(Debug)]
pub(crate) struct Throttle {
    per_sec: f64,
    burst: f64,
    left: f64,
    at: Instant,
}

impl Throttle {
    /// `burst` units at once and `per_sec` in the long run.
    pub(crate) fn new(per_sec: u32, burst: u32, now: Instant) -> Self {
        Self { per_sec: per_sec.max(1).into(), burst: burst.into(), left: burst.into(), at: now }
    }

    /// Spend `cost` units. Returns how long to wait before the next message is read.
    pub(crate) fn spend(&mut self, cost: u32, now: Instant) -> Duration {
        let earned = now.saturating_duration_since(self.at).as_secs_f64() * self.per_sec;
        self.at = now;
        self.left = (self.left + earned).min(self.burst) - f64::from(cost);
        Duration::from_secs_f64((-self.left).max(0.0) / self.per_sec)
    }
}

/// Wait for `wait`, or until `stopped`.
pub(crate) fn hold_back(wait: Duration, stopped: impl Fn() -> bool) {
    if wait.is_zero() {
        return;
    }
    let until = Instant::now() + wait;
    while !stopped() {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        std::thread::sleep(left.min(Duration::from_millis(50)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn an_address_gets_no_more_than_its_share() {
        let crowd = Crowd::default();
        let mut inside: Vec<Place> = (0..3).map(|_| crowd.enter(ip("203.0.113.1"), 3).unwrap()).collect();
        assert!(crowd.enter(ip("203.0.113.1"), 3).is_none());
        assert!(crowd.enter(ip("::ffff:203.0.113.1"), 3).is_none(), "the same address, written as IPv6");
        assert!(crowd.enter(ip("203.0.113.2"), 3).is_some(), "others are not affected");
        inside.pop();
        assert!(crowd.enter(ip("203.0.113.1"), 3).is_some(), "a place that is free again can be taken");
        drop(inside);
        let _all: Vec<Place> = (0..9).map(|_| crowd.enter(ip("203.0.113.1"), 0).unwrap()).collect();
        drop(_all);
        assert!(crowd.lock().is_empty(), "nobody is remembered after they left");
    }

    #[test]
    fn an_ipv6_network_is_one_address_and_the_local_network_is_not_counted() {
        let crowd = Crowd::default();
        let _one = crowd.enter(ip("2001:db8:1:2::1"), 1).unwrap();
        assert!(crowd.enter(ip("2001:db8:1:2:ffff::9"), 1).is_none());
        assert!(crowd.enter(ip("2001:db8:1:3::1"), 1).is_some());
        for near in ["127.0.0.1", "10.0.0.7", "192.0.2.0", "::1", "fd00::1", "fe80::1", "100.64.0.1"] {
            let near = ip(near);
            let counted = near == ip("192.0.2.0");
            assert_eq!(counted_address(near).is_some(), counted, "{near}");
        }
    }

    #[test]
    fn an_allowance_comes_back_after_its_window() {
        let (one, other) = (counted_address(ip("203.0.113.1")), counted_address(ip("203.0.113.2")));
        let mut allowance = Allowance::new(2, Duration::from_secs(1));
        let mut take = |ip, now| {
            let ok = allowance.allows(ip, now);
            assert_eq!(allowance.allows(ip, now), ok, "asking costs nothing");
            if ok {
                allowance.spend(ip, now);
            }
            ok
        };
        assert!(take(one, 0) && take(one, 500));
        assert!(!take(one, 999));
        assert!(take(other, 999));
        assert!(take(one, 1_000));
        assert!((0..9).all(|_| take(None, 1_000)), "the local network is not counted");
        let mut unlimited = Allowance::new(0, Duration::from_secs(1));
        unlimited.spend(one, 0);
        assert!(unlimited.allows(one, 0));
    }

    #[test]
    fn whoever_asks_too_much_waits_and_loses_nothing() {
        let start = Instant::now();
        let mut throttle = Throttle::new(10, 20, start);
        for _ in 0..20 {
            assert_eq!(throttle.spend(1, start), Duration::ZERO);
        }
        assert_eq!(throttle.spend(5, start), Duration::from_millis(500));
        let later = start + Duration::from_millis(500);
        assert_eq!(throttle.spend(1, later), Duration::from_millis(100));
        let rested = start + Duration::from_secs(60);
        assert_eq!(throttle.spend(20, rested), Duration::ZERO, "a full burst again, and no more");
        assert_eq!(throttle.spend(10, rested), Duration::from_secs(1));
    }

    #[test]
    fn a_server_that_stops_waits_for_nobody() {
        let start = Instant::now();
        hold_back(Duration::from_secs(60), || start.elapsed() >= Duration::from_millis(20));
        assert!(start.elapsed() < Duration::from_secs(10));
    }
}
