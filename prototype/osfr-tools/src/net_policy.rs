//! Which addresses the servers may listen on and accept packets from
//! (Security Model L1). Loopback is always fine; `--allow-lan` additionally
//! allows private networks and the VPN range, never wildcard or public.

use std::collections::BTreeMap;
use std::io;
use std::net::IpAddr;
use std::time::{Duration, Instant};

/// A private-network address: RFC 1918, link-local, IPv4 shared space
/// 100.64.0.0/10 (Tailscale and other VPNs), or IPv6 unique-local.
pub fn is_private_network(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            v4.is_private() || v4.is_link_local() || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(v6) => (v6.segments()[0] & 0xfe00) == 0xfc00,
    }
}

/// May a server bind or accept traffic from `ip`?
pub fn allowed(ip: IpAddr, allow_lan: bool) -> bool {
    ip.is_loopback() || (allow_lan && is_private_network(ip))
}

/// L075 (owner 2026-10-30: port-forwarded and hosted realms): `--allow-public` lets a server bind
/// the wildcard address; nothing else opens a public bind.
pub fn bind_allowed(bind: IpAddr, allow_lan: bool, allow_public: bool) -> bool {
    (allow_public && bind.is_unspecified()) || allowed(bind, allow_lan)
}

/// A server on the wildcard address (only reachable through [`bind_allowed`] with
/// `--allow-public`) admits every peer; otherwise the [`allowed`] rule applies.
pub fn admits(bind: IpAddr, peer: IpAddr, allow_lan: bool) -> bool {
    bind.is_unspecified() || allowed(peer, allow_lan)
}

/// Whether a failed UDP receive only means "nothing to read now". On Windows an ICMP reply from
/// any stranger surfaces as an error of the next read (WSAECONNRESET 10054 for a closed port,
/// WSAENETRESET 10052 for an expired TTL), a sleeping or roaming PC reports its network down, and a PC
/// short of memory has no buffer to spare for a moment (WSAENOBUFS 10055).
/// None of these may stop a server.
pub fn nothing_received(error: &io::Error) -> bool {
    use io::ErrorKind::{ConnectionReset, Interrupted, TimedOut, WouldBlock};
    matches!(error.kind(), WouldBlock | TimedOut | ConnectionReset | Interrupted)
        // WSAEMSGSIZE, WSAENETDOWN, WSAENETUNREACH, WSAENETRESET, WSAECONNABORTED, WSAENOBUFS,
        // WSAEHOSTDOWN, WSAEHOSTUNREACH
        || (cfg!(windows)
            && matches!(
                error.raw_os_error(),
                Some(10040 | 10050 | 10051 | 10052 | 10053 | 10055 | 10064 | 10065)
            ))
}

/// What a server with bounded session slots does with one more peer.
#[derive(Debug, PartialEq, Eq)]
pub enum Admission<K> {
    Free,
    /// End this session first: it holds a slot without having authenticated.
    Evict(K),
    Full,
}

/// (R) How long a connection may hold a slot others need before it has authenticated. The real
/// client sends its login in the first round trip.
pub const SLOT_GRACE: Duration = Duration::from_secs(2);

/// Admission to `total` slots, at most `per_ip` of them for one address (this PC excepted).
/// `held` lists each session's key, address and, until it has authenticated, its start. UDP source
/// addresses can be forged, so silent half-open sessions must not keep players out: under pressure
/// the oldest one past [`SLOT_GRACE`] makes room. An authenticated session never does.
pub fn admission<K>(
    held: impl Iterator<Item = (K, IpAddr, Option<Instant>)>,
    (total, per_ip): (usize, usize),
    ip: IpAddr,
    now: Instant,
) -> Admission<K> {
    let held: Vec<_> = held.collect();
    let same = held.iter().filter(|(_, held, _)| *held == ip).count();
    let crowded = !ip.is_loopback() && same >= per_ip;
    if held.len() < total && !crowded {
        return Admission::Free;
    }
    held.into_iter()
        .filter(|(_, held, _)| !crowded || *held == ip)
        .filter_map(|(key, _, since)| Some((since?, key)))
        .filter(|(since, _)| now.saturating_duration_since(*since) >= SLOT_GRACE)
        .min_by_key(|(since, _)| *since)
        .map_or(Admission::Full, |(_, key)| Admission::Evict(key))
}

/// Token bucket on a monotonic clock (Security Model L6).
#[derive(Clone, Copy, Debug)]
pub struct Bucket {
    tokens: f64,
    last: Instant,
}

impl Bucket {
    pub fn full(burst: f64, now: Instant) -> Self {
        Self {
            tokens: burst,
            last: now,
        }
    }

    /// Spend `cost` tokens refilled at `rate` per second up to `burst`;
    /// false means over budget (nothing is spent).
    pub fn take(&mut self, cost: f64, rate: f64, burst: f64, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.last).as_secs_f64();
        self.tokens = (self.tokens + elapsed * rate).min(burst);
        self.last = now;
        if self.tokens < cost {
            return false;
        }
        self.tokens -= cost;
        true
    }

    /// Take back one token that `take` spent. `take` keeps it within the burst.
    pub fn give_back(&mut self) {
        self.tokens += 1.0;
    }
}

/// One bucket per key, with a bounded key set so a spray of keys cannot grow
/// memory: when full, idle (refilled) keys are evicted first and a new key is
/// refused if none are idle.
#[derive(Debug)]
pub struct KeyedBuckets<K: Ord> {
    buckets: BTreeMap<K, Bucket>,
    rate: f64,
    burst: f64,
    max_keys: usize,
}

impl<K: Ord> KeyedBuckets<K> {
    pub fn new(rate: f64, burst: f64, max_keys: usize) -> Self {
        Self {
            buckets: BTreeMap::new(),
            rate,
            burst,
            max_keys,
        }
    }

    pub fn allow(&mut self, key: K, now: Instant) -> bool {
        let (rate, burst) = (self.rate, self.burst);
        if !self.buckets.contains_key(&key) && self.buckets.len() >= self.max_keys {
            // A bucket that could pay a whole burst is idle.
            // ponytail: at most `max_keys` probes on a new key at capacity; no LRU/cache dependency.
            self.buckets.retain(|_, b| {
                let mut probe = *b;
                !probe.take(burst, rate, burst, now)
            });
            if self.buckets.len() >= self.max_keys {
                return false;
            }
        }
        self.buckets
            .entry(key)
            .or_insert_with(|| Bucket::full(burst, now))
            .take(1.0, rate, burst, now)
    }

    /// How long until `allow` lets this key through again; `None` when it would now.
    pub fn wait(&self, key: &K, now: Instant) -> Option<Duration> {
        let bucket = self.buckets.get(key)?;
        let elapsed = now.saturating_duration_since(bucket.last).as_secs_f64();
        let missing = 1.0 - (bucket.tokens + elapsed * self.rate);
        (missing > 0.0).then(|| Duration::from_secs_f64(missing / self.rate))
    }

    /// Undo one `allow` of this key.
    pub fn give_back(&mut self, key: &K) {
        if let Some(bucket) = self.buckets.get_mut(key) {
            bucket.give_back();
        }
    }

    pub fn len(&self) -> usize {
        self.buckets.len()
    }

    /// Forget one key so its next `allow` starts with a full burst.
    pub fn remove(&mut self, key: &K) {
        self.buckets.remove(key);
    }

    pub fn is_empty(&self) -> bool {
        self.buckets.is_empty()
    }
}

/// One bucket per source IP.
pub type IpLimiter = KeyedBuckets<IpAddr>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_always_lan_only_when_allowed_never_public_or_wildcard() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        for lan in [
            "192.168.1.20",
            "10.0.0.5",
            "172.16.3.4",
            "169.254.1.1",
            "100.101.2.3",
            "fd12::1",
        ] {
            assert!(allowed(ip(lan), true), "{lan}");
            assert!(!allowed(ip(lan), false), "{lan} without --allow-lan");
        }
        for bad in ["0.0.0.0", "8.8.8.8", "100.128.0.1", "::", "2001:db8::1"] {
            assert!(!allowed(ip(bad), true), "{bad}");
        }
        assert!(allowed(ip("127.0.0.1"), false));
        assert!(allowed(ip("::1"), false));
    }

    #[test]
    fn only_allow_public_opens_the_wildcard_bind_which_admits_every_peer() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        for wildcard in ["0.0.0.0", "::"] {
            assert!(bind_allowed(ip(wildcard), true, true), "{wildcard}");
            assert!(
                !bind_allowed(ip(wildcard), true, false),
                "{wildcard} without --allow-public"
            );
            assert!(admits(ip(wildcard), ip("8.8.8.8"), false));
        }
        // A public bind on a specific address stays refused; a LAN bind keeps the LAN rule.
        assert!(!bind_allowed(ip("8.8.8.8"), true, true));
        assert!(!admits(ip("192.168.1.20"), ip("8.8.8.8"), true));
        assert!(admits(ip("192.168.1.20"), ip("10.0.0.5"), true));
    }

    #[test]
    #[cfg(windows)]
    fn a_strangers_icmp_reply_or_a_sleeping_network_is_not_a_reason_to_stop() {
        for code in [10035, 10040, 10050, 10051, 10052, 10053, 10054, 10055, 10060, 10064, 10065] {
            assert!(nothing_received(&io::Error::from_raw_os_error(code)), "{code}");
        }
        for code in [10038, 10013, 10022] {
            // Not a socket, access denied, invalid argument: a broken server should say so.
            assert!(!nothing_received(&io::Error::from_raw_os_error(code)), "{code}");
        }
    }

    #[test]
    fn half_open_sessions_make_room_but_players_never_do() {
        let start = Instant::now();
        let ip = |n: u8| IpAddr::from([10, 0, 0, n]);
        let ask = |held: &[(u8, IpAddr, Option<Instant>)], peer, after| {
            admission(held.iter().copied(), (3, 2), peer, start + Duration::from_millis(after))
        };
        let later = start + Duration::from_millis(500);
        let open = [(1, ip(1), None), (2, ip(2), Some(later)), (3, ip(3), Some(start))];
        assert_eq!(ask(&open[..2], ip(4), 0), Admission::Free);
        assert_eq!(ask(&open, ip(4), 1_999), Admission::Full, "a login in progress keeps its slot");
        assert_eq!(ask(&open, ip(4), 2_000), Admission::Evict(3), "the oldest half-open one");
        let players = [(1, ip(1), None), (2, ip(2), None), (3, ip(3), None)];
        assert_eq!(ask(&players, ip(4), 60_000), Admission::Full);
        // One address at its cap may only push out its own.
        let mine = [(1, ip(9), None), (2, ip(9), Some(later)), (3, ip(3), Some(start))];
        assert_eq!(ask(&mine, ip(9), 60_000), Admission::Evict(2));
        assert_eq!(ask(&[(1, ip(9), None), (2, ip(9), None)], ip(9), 60_000), Admission::Full);
        let local = IpAddr::from([127, 0, 0, 1]);
        assert_eq!(ask(&[(1, local, None), (2, local, None)], local, 0), Admission::Free);
    }

    #[test]
    fn buckets_allow_a_burst_then_refill_at_their_rate() {
        let start = Instant::now();
        let mut bucket = Bucket::full(10.0, start);
        assert!((0..10).all(|_| bucket.take(1.0, 5.0, 10.0, start)));
        assert!(!bucket.take(1.0, 5.0, 10.0, start));
        let later = start + std::time::Duration::from_millis(400); // 2 tokens
        assert!(bucket.take(1.0, 5.0, 10.0, later) && bucket.take(1.0, 5.0, 10.0, later));
        assert!(!bucket.take(1.0, 5.0, 10.0, later));
    }

    #[test]
    fn removing_a_key_starts_it_with_a_fresh_burst() {
        let now = Instant::now();
        let mut limiter = KeyedBuckets::new(1.0, 1.0, 4);
        assert!(limiter.allow(7, now) && !limiter.allow(7, now));
        limiter.remove(&7);
        assert!(limiter.allow(7, now), "a forgotten key gets a full burst");
        assert_eq!(limiter.len(), 1);
    }

    #[test]
    fn ip_limiter_keeps_its_key_set_bounded() {
        let now = Instant::now();
        let ip = |n: u8| IpAddr::from([10, 0, 0, n]);
        let mut limiter = IpLimiter::new(5.0, 10.0, 2);
        assert!(limiter.allow(ip(1), now) && limiter.allow(ip(2), now));
        assert!(!limiter.allow(ip(3), now)); // both keys busy: refused, not grown
        let idle = now + std::time::Duration::from_secs(3);
        assert!(limiter.allow(ip(3), idle)); // idle keys evicted
        assert!(limiter.len() <= 2);
    }
}
