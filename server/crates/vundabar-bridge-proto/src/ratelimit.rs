//! Pure-Rust bounded per-key token-bucket rate limiter with idle cleanup and
//! oldest-entry eviction.

use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const SWEEP_INTERVAL: Duration = Duration::from_secs(60);
const FULL_SWEEP_COOLDOWN: Duration = Duration::from_secs(1);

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

    fn is_idle(&self, rpm: u32, burst: u32, now: Instant) -> bool {
        let elapsed = now.duration_since(self.last_refill).as_secs_f64();
        let refill_rate = f64::from(rpm) / 60.0;
        self.tokens + elapsed * refill_rate >= f64::from(burst)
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

struct LimiterState<K> {
    buckets: HashMap<K, Bucket>,
    last_sweep: Instant,
}

/// Bounded in-memory token bucket keyed by `K` (account ID, client IP, etc.).
pub struct KeyedRateLimiter<K> {
    rpm: u32,
    burst: u32,
    max_keys: usize,
    state: Mutex<LimiterState<K>>,
}

impl<K: Eq + Hash + Clone> KeyedRateLimiter<K> {
    #[must_use]
    pub fn new(rpm: u32, burst: u32, max_keys: usize) -> Self {
        Self {
            rpm,
            burst,
            max_keys: max_keys.max(1),
            state: Mutex::new(LimiterState {
                buckets: HashMap::new(),
                last_sweep: Instant::now(),
            }),
        }
    }

    /// Consume one token for `key`, returning `false` when rate-limited.
    #[must_use]
    pub fn allow(&self, key: K) -> bool {
        let now = Instant::now();
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        if let Some(bucket) = state.buckets.get_mut(&key) {
            return bucket.allow(self.rpm, self.burst, now);
        }
        self.insert_new(&mut state, key, now)
    }

    /// Consume one token for a borrowed key `key`, allocating only when a new
    /// bucket must be inserted.
    #[must_use]
    pub fn allow_ref<Q>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ToOwned<Owned = K> + ?Sized,
    {
        let now = Instant::now();
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        if let Some(bucket) = state.buckets.get_mut(key) {
            return bucket.allow(self.rpm, self.burst, now);
        }
        self.insert_new(&mut state, key.to_owned(), now)
    }

    fn insert_new(&self, state: &mut LimiterState<K>, key: K, now: Instant) -> bool {
        let elapsed = now.duration_since(state.last_sweep);
        if elapsed >= SWEEP_INTERVAL
            || (state.buckets.len() >= self.max_keys && elapsed >= FULL_SWEEP_COOLDOWN)
        {
            state
                .buckets
                .retain(|_, b| !b.is_idle(self.rpm, self.burst, now));
            state.last_sweep = now;
        }
        if state.buckets.len() >= self.max_keys
            && let Some(oldest) = state
                .buckets
                .iter()
                .min_by_key(|(_, b)| b.last_refill)
                .map(|(k, _)| k.clone())
        {
            let _ = state.buckets.remove(&oldest);
        }
        let mut bucket = Bucket::new(self.burst, now);
        let allowed = bucket.allow(self.rpm, self.burst, now);
        let _ = state.buckets.insert(key, bucket);
        allowed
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
        let count = limiter.state.lock().map(|s| s.buckets.len()).unwrap_or(0);
        assert!(count <= 2);
    }

    #[test]
    fn allow_ref_supports_borrowed_string_lookup() {
        let limiter: KeyedRateLimiter<String> = KeyedRateLimiter::new(60, 2, 4);
        assert!(limiter.allow_ref("127.0.0.1"));
        assert!(limiter.allow_ref("127.0.0.1"));
        assert!(!limiter.allow_ref("127.0.0.1"));
        assert!(limiter.allow_ref("10.0.0.1"));
    }

    #[test]
    fn periodic_sweep_drops_idle_buckets() {
        let limiter: KeyedRateLimiter<String> = KeyedRateLimiter::new(6000, 1, 8);
        assert!(limiter.allow_ref("idle"));
        let aged = if let Ok(mut state) = limiter.state.lock()
            && let Some(past) = Instant::now().checked_sub(Duration::from_secs(120))
        {
            state.last_sweep = past;
            if let Some(bucket) = state.buckets.get_mut("idle") {
                bucket.last_refill = past;
            }
            true
        } else {
            false
        };
        if aged {
            assert!(limiter.allow_ref("fresh"));
            let has_idle = limiter
                .state
                .lock()
                .map(|s| s.buckets.contains_key("idle"))
                .unwrap_or(true);
            assert!(!has_idle);
        }
    }
}
