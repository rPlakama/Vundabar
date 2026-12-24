//! Startup phase tracing (`VUNDABAR_STARTUP_TRACE=1`).
//!
//! Zero cost when disabled: no `Instant` is sampled and no formatting occurs
//! unless the trace was constructed enabled. Timings are written to stderr as
//! `vundabar-startup: <phase> <elapsed_ms>ms` lines that the benchmark script
//! parses (`docs/benchmarks.md`).

use std::time::Instant;

/// Optional phase timer.
#[derive(Debug, Clone)]
pub struct StartupTrace {
    start: Option<Instant>,
}

impl StartupTrace {
    /// Create a trace; disabled traces are a no-op wrapper around `None`.
    #[must_use]
    pub fn new(enabled: bool) -> Self {
        Self {
            start: enabled.then(Instant::now),
        }
    }

    /// Create from the `VUNDABAR_STARTUP_TRACE` environment variable.
    #[must_use]
    pub fn from_env() -> Self {
        Self::new(crate::config::Config::startup_trace_enabled())
    }

    /// True when tracing is enabled.
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.start.is_some()
    }

    /// Record and print a phase boundary. Returns elapsed milliseconds when
    /// enabled (useful for tests and benchmarks), otherwise `None`.
    pub fn mark(&self, phase: &str) -> Option<u64> {
        let start = self.start?;
        let elapsed = start.elapsed();
        let ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
        eprintln!("vundabar-startup: {phase} {ms}ms");
        Some(ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_trace_has_zero_cost_semantics() {
        let trace = StartupTrace::new(false);
        assert!(!trace.enabled());
        assert_eq!(trace.mark("boot"), None);
    }

    #[test]
    fn enabled_trace_marks_phases() {
        let trace = StartupTrace::new(true);
        assert!(trace.enabled());
        let first = trace.mark("test-phase");
        assert!(first.is_some());
    }
}
