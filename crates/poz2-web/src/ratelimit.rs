//! Sliding-window submission limits: per client address and for the whole site.
//!
//! Every POST attempt counts against its address (so a bot sending junk is slowed as much
//! as one sending reports); only saved reports count against the site-wide cap, so junk
//! from one address cannot lock everyone else out.

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, Ipv6Addr};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub per_ip: usize,
    pub per_ip_window: Duration,
    pub global: usize,
    pub global_window: Duration,
}

impl Default for Limits {
    /// 10 reports per 15 minutes per address, 60 per hour in total.
    fn default() -> Self {
        Limits {
            per_ip: 10,
            per_ip_window: Duration::from_secs(15 * 60),
            global: 60,
            global_window: Duration::from_secs(60 * 60),
        }
    }
}

impl Limits {
    /// For pages that only read: 120 requests per minute per address.
    pub fn reading() -> Self {
        Limits {
            per_ip: 120,
            per_ip_window: Duration::from_secs(60),
            global: usize::MAX,
            global_window: Duration::from_secs(60),
        }
    }

    /// For starting a Steam sign-in: 20 per 10 minutes per address.
    pub fn linking() -> Self {
        Limits {
            per_ip: 20,
            per_ip_window: Duration::from_secs(10 * 60),
            global: usize::MAX,
            global_window: Duration::from_secs(60),
        }
    }

    /// For duels in the encyclopedia, each of which is twenty fights: 12 per minute per address,
    /// 300 per 10 minutes in total.
    pub fn dueling() -> Self {
        Limits {
            per_ip: 12,
            per_ip_window: Duration::from_secs(60),
            global: 300,
            global_window: Duration::from_secs(10 * 60),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    PerIp { retry_after_secs: u64 },
    Global { retry_after_secs: u64 },
}

impl Refusal {
    pub fn retry_after_secs(&self) -> u64 {
        match self {
            Refusal::PerIp { retry_after_secs } | Refusal::Global { retry_after_secs } => {
                *retry_after_secs
            }
        }
    }
}

pub struct RateLimiter {
    limits: Limits,
    per_ip: HashMap<IpAddr, VecDeque<Instant>>,
    global: VecDeque<Instant>,
}

fn prune(q: &mut VecDeque<Instant>, window: Duration, now: Instant) {
    while q.front().is_some_and(|&t| now.duration_since(t) >= window) {
        q.pop_front();
    }
}

fn retry_after(q: &VecDeque<Instant>, window: Duration, now: Instant) -> u64 {
    q.front()
        .map(|&t| {
            window
                .saturating_sub(now.duration_since(t))
                .as_secs()
                .max(1)
        })
        .unwrap_or(1)
}

/// The address a limit counts against. One IPv6 visitor holds a whole /64, so the limit
/// covers the network; an IPv4 address written as IPv6 is that IPv4 address.
fn bucket(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => Ipv6Addr::from_bits(v6.to_bits() & !u128::from(u64::MAX)).into(),
        v4 => v4,
    }
}

impl RateLimiter {
    pub fn new(limits: Limits) -> Self {
        RateLimiter {
            limits,
            per_ip: HashMap::new(),
            global: VecDeque::new(),
        }
    }

    /// Count one attempt from `ip`; refuse if this address or the site is over its limit.
    pub fn attempt(&mut self, ip: IpAddr, now: Instant) -> Result<(), Refusal> {
        let l = self.limits;
        if self.per_ip.len() > 10_000 {
            self.per_ip.retain(|_, q| {
                prune(q, l.per_ip_window, now);
                !q.is_empty()
            });
        }
        prune(&mut self.global, l.global_window, now);
        if self.global.len() >= l.global {
            return Err(Refusal::Global {
                retry_after_secs: retry_after(&self.global, l.global_window, now),
            });
        }
        let q = self.per_ip.entry(bucket(ip)).or_default();
        prune(q, l.per_ip_window, now);
        if q.len() >= l.per_ip {
            return Err(Refusal::PerIp {
                retry_after_secs: retry_after(q, l.per_ip_window, now),
            });
        }
        q.push_back(now);
        Ok(())
    }

    /// Count one saved report against the site-wide cap.
    pub fn saved(&mut self, now: Instant) {
        self.global.push_back(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(n: u8) -> IpAddr {
        IpAddr::from([203, 0, 113, n])
    }

    #[test]
    fn per_ip_window_slides() {
        let mut rl = RateLimiter::new(Limits::default());
        let t0 = Instant::now();
        for _ in 0..10 {
            rl.attempt(ip(1), t0).unwrap();
        }
        assert!(matches!(rl.attempt(ip(1), t0), Err(Refusal::PerIp { .. })));
        assert!(
            rl.attempt(ip(2), t0).is_ok(),
            "other addresses are not affected"
        );
        let later = t0 + Duration::from_secs(15 * 60);
        assert!(rl.attempt(ip(1), later).is_ok(), "the window slides");
    }

    #[test]
    fn m86_one_ipv6_network_is_one_visitor() {
        let mut rl = RateLimiter::new(Limits::default());
        let t0 = Instant::now();
        let v6 = |s: &str| s.parse::<IpAddr>().unwrap();
        for n in 0..10 {
            rl.attempt(v6(&format!("2001:db8:1:2::{n:x}")), t0).unwrap();
        }
        assert!(matches!(
            rl.attempt(v6("2001:db8:1:2:ffff:1:2:3"), t0),
            Err(Refusal::PerIp { .. })
        ));
        assert!(rl.attempt(v6("2001:db8:1:3::1"), t0).is_ok());
        for _ in 0..10 {
            rl.attempt(v6("::ffff:203.0.113.1"), t0).unwrap();
        }
        assert!(rl.attempt(ip(1), t0).is_err(), "the same IPv4 address");
        assert!(rl.attempt(ip(2), t0).is_ok());
    }

    #[test]
    fn global_cap_counts_saved_reports() {
        let limits = Limits {
            global: 3,
            ..Limits::default()
        };
        let mut rl = RateLimiter::new(limits);
        let t0 = Instant::now();
        for n in 0..3 {
            rl.attempt(ip(n), t0).unwrap();
            rl.saved(t0);
        }
        assert!(matches!(rl.attempt(ip(9), t0), Err(Refusal::Global { .. })));
        assert!(rl.attempt(ip(9), t0 + Duration::from_secs(3600)).is_ok());
    }
}
