//! Pure-Rust bounded per-key token-bucket rate limiter with oldest-entry eviction.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Mutex;
use std::time::Instant;

struct Bucket {
    tokens: f64,
    last_refill: Instant,
}

impl Bucket {
    fn new(burst: u32, now: Instant) -> Self {
        Self {
            tokens: f64::from(burst),
            last_refill: now,
        }
    }

    fn allow(&mut self, rpm: u32, burst: u32, now: Instant) -> bool {
        let elapsed = now.duration_since(self.last_refill).as_secs_f64();
        let refill_rate = f64::from(rpm) / 60.0;
        self.tokens = (self.tokens + elapsed * refill_rate).min(f64::from(burst));
        self.last_refill = now;
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

/// Bounded in-memory token bucket keyed by `K` (account ID, client IP, etc.).
pub struct KeyedRateLimiter<K> {
    rpm: u32,
    burst: u32,
    max_keys: usize,
    buckets: Mutex<HashMap<K, Bucket>>,
}

impl<K: Eq + Hash + Clone> KeyedRateLimiter<K> {
    #[must_use]
    pub fn new(rpm: u32, burst: u32, max_keys: usize) -> Self {
        Self {
            rpm,
            burst,
            max_keys: max_keys.max(1),
            buckets: Mutex::new(HashMap::new()),
        }
    }

    /// Consume one token for `key`, returning `false` when rate-limited.
    #[must_use]
    pub fn allow(&self, key: K) -> bool {
        let now = Instant::now();
        let Ok(mut map) = self.buckets.lock() else {
            return false;
        };
        if map.len() >= self.max_keys
            && !map.contains_key(&key)
            && let Some(oldest) = map
                .iter()
                .min_by_key(|(_, b)| b.last_refill)
                .map(|(k, _)| k.clone())
        {
            let _ = map.remove(&oldest);
        }
        let bucket = map
            .entry(key)
            .or_insert_with(|| Bucket::new(self.burst, now));
        bucket.allow(self.rpm, self.burst, now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_burst_and_evicts_oldest() {
        let limiter = KeyedRateLimiter::new(60, 2, 2);
        assert!(limiter.allow("a"));
        assert!(limiter.allow("a"));
        assert!(!limiter.allow("a"));
        assert!(limiter.allow("b"));
        // Third distinct key triggers eviction of the oldest entry.
        assert!(limiter.allow("c"));
        let count = limiter.buckets.lock().map(|m| m.len()).unwrap_or(0);
        assert!(count <= 2);
    }
}
