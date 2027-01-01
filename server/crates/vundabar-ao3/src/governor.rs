//! Passive AO3 request governor — re-exported from `vundabar_metadata::governor`
//! so AO3 and music metadata providers share one deterministic limiter.

pub use vundabar_metadata::governor::{
    MAX_RPM, MIN_RPM, RateGovernor, RetryPolicy, SharedGovernor, backoff_delay, is_retryable_status,
};
