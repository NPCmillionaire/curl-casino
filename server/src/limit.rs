//! Rate limits, kept in memory.

use std::collections::HashMap;
use std::net::IpAddr;

/// Allows `max` uses per key in each window, starting at the key's first use.
pub struct Limiter {
    max: u32,
    window_secs: i64,
    used: HashMap<String, (i64, u32)>,
    next_sweep: i64,
}

impl Limiter {
    pub fn new(max: u32, window_secs: i64) -> Self {
        Limiter {
            max,
            window_secs,
            used: HashMap::new(),
            next_sweep: 0,
        }
    }

    pub fn allow(&mut self, key: &str, now: i64) -> bool {
        let window = self.window_secs;
        if now >= self.next_sweep {
            self.used.retain(|_, (start, _)| now - *start < window);
            self.next_sweep = now + window;
        }
        let (start, count) = self.used.entry(key.to_string()).or_insert((now, 0));
        if now - *start >= window {
            (*start, *count) = (now, 0);
        }
        *count += 1;
        *count <= self.max
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.used.len()
    }
}

/// One key per IPv4 address or IPv6 /64, since one home gets a whole /64.
pub fn address_key(address: IpAddr) -> String {
    match address.to_canonical() {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => {
            let [a, b, c, d, ..] = v6.segments();
            format!("{a:x}:{b:x}:{c:x}:{d:x}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limiter_forgets() {
        let mut l = Limiter::new(2, 60);
        assert!(l.allow("a", 0) && l.allow("a", 59));
        assert!(!l.allow("a", 59));
        assert!(l.allow("b", 59));
        assert!(l.allow("a", 60));
        // By 200 both windows are over, so only the new key is remembered.
        assert!(l.allow("c", 200));
        assert_eq!(l.len(), 1);
    }

    #[test]
    fn addresses_group_by_network() {
        let key = |text: &str| address_key(text.parse().unwrap());
        assert_eq!(key("2001:db8:1:2::1"), key("2001:db8:1:2:ffff::9"));
        assert_ne!(key("2001:db8:1:2::1"), key("2001:db8:1:3::1"));
        assert_ne!(key("10.0.0.1"), key("10.0.0.2"));
        assert_eq!(key("::ffff:10.0.0.1"), key("10.0.0.1"));
    }
}
