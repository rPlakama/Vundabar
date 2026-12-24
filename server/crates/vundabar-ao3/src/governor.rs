//! Passive AO3 request governor: a serialized token-bucket rate limiter plus
//! exponential backoff policy for `429`/`5xx` responses.
//!
//! Design goals:
//! * **Passive** — requests are spaced at least `60s / rate_limit_rpm` apart.
//!   Slots are reserved in order under a short critical section; callers sleep
//!   outside the lock, so concurrent tasks queue at the scheduled instants and
//!   never fire parallel bursts at AO3.
//! * **Bounded backoff** — the client retries `429` / `5xx` responses at most
//!   `RetryPolicy::max_retries` times; delays double from `base_delay` and are
//!   capped at `max_delay`.
//! * **Deterministic** — no jitter and no global state, so unit tests can
//!   pause Tokio time and assert exact spacing.

use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use tokio::time::Instant;

/// Lowest accepted rate (1 request per minute).
pub const MIN_RPM: u32 = 1;
/// Highest accepted rate (2 requests per second).
pub const MAX_RPM: u32 = 120;

/// Retry/backoff policy for `429` and `5xx` responses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Number of retries after the initial attempt (0 = no retries).
    pub max_retries: u32,
    /// Delay before the first retry; doubled for each subsequent attempt.
    pub base_delay: Duration,
    /// Upper bound applied to every backoff delay.
    pub max_delay: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 2,
            base_delay: Duration::from_millis(500),
            max_delay: Duration::from_secs(8),
        }
    }
}

impl RetryPolicy {
    /// Build a retry policy, clamping delays into sane bounds.
    #[must_use]
    pub fn new(max_retries: u32, base_delay: Duration, max_delay: Duration) -> Self {
        let max_delay = max_delay.max(base_delay);
        Self {
            max_retries: max_retries.min(5),
            base_delay,
            max_delay,
        }
    }
}

/// Whether an HTTP status should be retried with backoff.
#[must_use]
pub fn is_retryable_status(status: u16) -> bool {
    status == 429 || (500..=599).contains(&status)
}

/// Exponential backoff delay for retry `attempt` (0-based): `base * 2^attempt`,
/// capped at `max_delay`.
#[must_use]
pub fn backoff_delay(attempt: u32, policy: RetryPolicy) -> Duration {
    let shift = attempt.min(16);
    let factor = 1u128 << shift;
    let base_millis = policy.base_delay.as_millis();
    let max_millis = policy.max_delay.as_millis();
    let millis = base_millis.saturating_mul(factor).min(max_millis);
    Duration::from_millis(u64::try_from(millis).unwrap_or(u64::MAX))
}

#[derive(Debug)]
struct GovernorState {
    /// Earliest instant the next request may start.
    next_allowed: Instant,
    /// Number of slots handed out (diagnostics/tests).
    reserved: u64,
}

/// Passive rate governor shared by every AO3 request of one client.
#[derive(Debug)]
pub struct RateGovernor {
    interval: Duration,
    rpm: u32,
    state: Mutex<GovernorState>,
}

impl RateGovernor {
    /// Create a governor for `rate_limit_rpm` requests per minute (clamped to
    /// `MIN_RPM..=MAX_RPM`). The first request is allowed immediately.
    #[must_use]
    pub fn new(rate_limit_rpm: u32) -> Self {
        let rpm = rate_limit_rpm.clamp(MIN_RPM, MAX_RPM);
        let interval = Duration::from_millis((60_000u64 / u64::from(rpm)).max(1));
        Self {
            interval,
            rpm,
            state: Mutex::new(GovernorState {
                next_allowed: Instant::now(),
                reserved: 0,
            }),
        }
    }

    /// Effective requests per minute after clamping.
    #[must_use]
    pub fn rpm(&self) -> u32 {
        self.rpm
    }

    /// Minimum spacing between consecutive requests.
    #[must_use]
    pub fn interval(&self) -> Duration {
        self.interval
    }

    /// Reserve the next request slot and sleep until it is due.
    ///
    /// The lock is only held to reserve a slot; the wait itself happens
    /// outside the lock so callers queue at distinct, evenly spaced instants.
    pub async fn acquire(&self) {
        let wait = {
            let mut state = self.state.lock();
            let now = Instant::now();
            let start = if state.next_allowed > now {
                state.next_allowed
            } else {
                now
            };
            state.next_allowed = start + self.interval;
            state.reserved += 1;
            start.saturating_duration_since(now)
        };
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }

    /// Reserve the next request slot and return how long the caller must wait
    /// (does not sleep). Exposed for deterministic tests/diagnostics.
    #[must_use]
    pub fn reserve(&self) -> Duration {
        let mut state = self.state.lock();
        let now = Instant::now();
        let start = if state.next_allowed > now {
            state.next_allowed
        } else {
            now
        };
        state.next_allowed = start + self.interval;
        state.reserved += 1;
        start.saturating_duration_since(now)
    }

    /// Total slots reserved since creation.
    #[must_use]
    pub fn reserved_count(&self) -> u64 {
        self.state.lock().reserved
    }
}

/// Shared handle used by the AO3 client.
pub type SharedGovernor = Arc<RateGovernor>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rpm_is_clamped_and_interval_derived() {
        assert_eq!(RateGovernor::new(0).rpm(), MIN_RPM);
        assert_eq!(RateGovernor::new(0).interval(), Duration::from_secs(60));
        assert_eq!(RateGovernor::new(120).rpm(), MAX_RPM);
        assert_eq!(
            RateGovernor::new(120).interval(),
            Duration::from_millis(500)
        );
        assert_eq!(RateGovernor::new(20).interval(), Duration::from_secs(3));
        assert_eq!(RateGovernor::new(999).rpm(), MAX_RPM);
    }

    #[test]
    fn retryable_statuses_are_429_and_5xx_only() {
        assert!(is_retryable_status(429));
        assert!(is_retryable_status(500));
        assert!(is_retryable_status(503));
        assert!(is_retryable_status(599));
        assert!(!is_retryable_status(200));
        assert!(!is_retryable_status(403));
        assert!(!is_retryable_status(404));
        assert!(!is_retryable_status(600));
    }

    #[test]
    fn backoff_doubles_and_caps() {
        let policy = RetryPolicy::new(5, Duration::from_millis(100), Duration::from_millis(800));
        assert_eq!(backoff_delay(0, policy), Duration::from_millis(100));
        assert_eq!(backoff_delay(1, policy), Duration::from_millis(200));
        assert_eq!(backoff_delay(2, policy), Duration::from_millis(400));
        assert_eq!(backoff_delay(3, policy), Duration::from_millis(800));
        assert_eq!(backoff_delay(4, policy), Duration::from_millis(800));
        assert_eq!(backoff_delay(64, policy), Duration::from_millis(800));
        // Huge base delays saturate instead of overflowing.
        let huge = RetryPolicy::new(
            1,
            Duration::from_secs(u64::MAX / 2),
            Duration::from_secs(u64::MAX),
        );
        let delay = backoff_delay(16, huge);
        assert!(delay <= huge.max_delay);
        assert_eq!(delay, Duration::from_millis(u64::MAX));
    }

    #[test]
    fn default_retry_policy_is_bounded() {
        let policy = RetryPolicy::default();
        assert_eq!(policy.max_retries, 2);
        assert_eq!(policy.base_delay, Duration::from_millis(500));
        assert_eq!(policy.max_delay, Duration::from_secs(8));
        let custom = RetryPolicy::new(99, Duration::from_millis(50), Duration::from_millis(10));
        assert_eq!(custom.max_retries, 5);
        assert_eq!(custom.max_delay, Duration::from_millis(50));
    }

    #[tokio::test(start_paused = true)]
    async fn reserve_spaces_slots_by_interval() {
        let governor = RateGovernor::new(120); // 500 ms interval
        assert_eq!(governor.reserve(), Duration::ZERO);
        assert_eq!(governor.reserve(), Duration::from_millis(500));
        assert_eq!(governor.reserve(), Duration::from_millis(1000));
        assert_eq!(governor.reserved_count(), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn acquire_serializes_requests_without_parallel_bursts() {
        let governor = Arc::new(RateGovernor::new(120)); // 500 ms spacing
        let start = Instant::now();
        let mut handles = Vec::new();
        for _ in 0..3 {
            let g = Arc::clone(&governor);
            handles.push(tokio::spawn(async move {
                g.acquire().await;
                Instant::now()
            }));
        }
        let mut stamps = Vec::new();
        for handle in handles {
            stamps.push(handle.await.expect("task"));
        }
        stamps.sort();
        assert!(
            stamps[0].duration_since(start) < Duration::from_millis(10),
            "first request should start immediately"
        );
        assert!(stamps[1].duration_since(stamps[0]) >= Duration::from_millis(490));
        assert!(stamps[2].duration_since(stamps[1]) >= Duration::from_millis(490));
        assert_eq!(governor.reserved_count(), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn acquire_waits_for_next_slot_after_previous_request() {
        let governor = RateGovernor::new(120);
        governor.acquire().await;
        let before = Instant::now();
        governor.acquire().await;
        let waited = Instant::now().duration_since(before);
        assert!(waited >= Duration::from_millis(490), "waited {waited:?}");
        assert!(waited <= Duration::from_millis(600), "waited {waited:?}");
    }
}
