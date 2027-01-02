//! Shared passive request governor: serialized token-bucket rate limiter plus
//! exponential backoff policy for `429`/`5xx` responses.
//!
//! Lifted from `vundabar-ao3` so AO3, music metadata providers (MusicBrainz,
//! Cover Art Archive, LRCLIB, iTunes, TheAudioDB, Apple Music), and any future
//! rate-limited external clients share one deterministic implementation.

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
    next_allowed: Instant,
    reserved: u64,
}

/// Passive rate governor shared by every request of one client.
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
    pub async fn acquire(&self) {
        let wait = self.reserve();
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }

    /// Reserve the next request slot and return how long the caller must wait.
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

/// Shared handle used by rate-limited HTTP clients.
pub type SharedGovernor = Arc<RateGovernor>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rpm_is_clamped_and_interval_derived() {
        assert_eq!(RateGovernor::new(0).rpm(), MIN_RPM);
        assert_eq!(RateGovernor::new(0).interval(), Duration::from_secs(60));
        assert_eq!(RateGovernor::new(60).interval(), Duration::from_secs(1));
        assert_eq!(RateGovernor::new(20).interval(), Duration::from_secs(3));
        assert_eq!(RateGovernor::new(999).rpm(), MAX_RPM);
    }

    #[test]
    fn retryable_statuses_and_backoff() {
        assert!(is_retryable_status(429));
        assert!(is_retryable_status(503));
        assert!(!is_retryable_status(404));
        let policy = RetryPolicy::new(5, Duration::from_millis(100), Duration::from_millis(800));
        assert_eq!(backoff_delay(0, policy), Duration::from_millis(100));
        assert_eq!(backoff_delay(3, policy), Duration::from_millis(800));
        assert_eq!(backoff_delay(64, policy), Duration::from_millis(800));
    }

    #[tokio::test(start_paused = true)]
    async fn reserve_spaces_slots_by_interval() {
        let governor = RateGovernor::new(120);
        assert_eq!(governor.reserve(), Duration::ZERO);
        assert_eq!(governor.reserve(), Duration::from_millis(500));
        assert_eq!(governor.reserve(), Duration::from_millis(1000));
        assert_eq!(governor.reserved_count(), 3);
    }

    #[test]
    fn default_retry_policy_is_bounded() {
        let p = RetryPolicy::default();
        assert!(p.max_retries >= 1 && p.max_retries <= 5);
        assert!(p.base_delay > Duration::ZERO);
        assert!(p.max_delay >= p.base_delay);
    }

    #[test]
    fn retryable_statuses_cover_429_and_5xx() {
        assert!(is_retryable_status(429));
        assert!(is_retryable_status(500));
        assert!(is_retryable_status(502));
        assert!(is_retryable_status(503));
        assert!(is_retryable_status(504));
        assert!(!is_retryable_status(200));
        assert!(!is_retryable_status(400));
        assert!(!is_retryable_status(403));
        assert!(!is_retryable_status(404));
    }

    #[tokio::test(start_paused = true)]
    async fn acquire_serializes_requests_without_parallel_bursts() {
        let gov = Arc::new(RateGovernor::new(60));
        let start = tokio::time::Instant::now();
        let g1 = Arc::clone(&gov);
        let g2 = Arc::clone(&gov);
        let t1 = tokio::spawn(async move {
            g1.acquire().await;
            tokio::time::Instant::now()
        });
        let t2 = tokio::spawn(async move {
            g2.acquire().await;
            tokio::time::Instant::now()
        });
        let r1 = t1.await;
        let r2 = t2.await;
        assert!(r1.is_ok() && r2.is_ok());
        if let (Ok(a), Ok(b)) = (r1, r2) {
            let gap = if a > b { a - b } else { b - a };
            assert!(gap >= Duration::from_secs(1), "gap={gap:?} start={start:?}");
        }
    }
}
