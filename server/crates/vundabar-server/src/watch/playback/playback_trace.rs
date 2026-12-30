//! Opt-in playback pipeline phase tracing (`VUNDABAR_PLAYBACK_TRACE=1`).
//!
//! Zero cost when disabled: no heap allocation, no `Instant` sampling, and no
//! formatting occurs unless enabled via environment variable or [`Self::new`].
//! Callers must never pass sensitive query parameters (such as `ticket`) or
//! raw filesystem paths in `detail`.

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

static PLAYBACK_TRACE_ENV: OnceLock<bool> = OnceLock::new();

fn playback_trace_env_enabled() -> bool {
    *PLAYBACK_TRACE_ENV.get_or_init(|| {
        std::env::var("VUNDABAR_PLAYBACK_TRACE")
            .ok()
            .as_deref()
            .is_some_and(|raw| raw.trim() == "1")
    })
}

struct TraceInner {
    kind: &'static str,
    start: Instant,
    stages: Mutex<Vec<(&'static str, Duration)>>,
}

/// Lightweight phase timer for playback requests.
#[derive(Clone)]
pub struct PlaybackTrace {
    inner: Option<Arc<TraceInner>>,
}

impl std::fmt::Debug for PlaybackTrace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlaybackTrace")
            .field("enabled", &self.inner.is_some())
            .finish()
    }
}

impl PlaybackTrace {
    /// Construct a trace explicitly; disabled traces hold `None`.
    #[must_use]
    pub fn new(enabled: bool, kind: &'static str) -> Self {
        let inner = enabled.then(|| {
            Arc::new(TraceInner {
                kind,
                start: Instant::now(),
                stages: Mutex::new(Vec::new()),
            })
        });
        Self { inner }
    }

    /// Construct a trace gated by the cached `VUNDABAR_PLAYBACK_TRACE` env var.
    #[must_use]
    pub fn from_env(kind: &'static str) -> Self {
        Self::new(playback_trace_env_enabled(), kind)
    }

    /// Returns `true` when stage timing is active.
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.inner.is_some()
    }

    /// Record a named stage boundary relative to trace creation.
    pub fn mark(&self, stage: &'static str) {
        let Some(inner) = &self.inner else {
            return;
        };
        let elapsed = inner.start.elapsed();
        inner.stages.lock().push((stage, elapsed));
    }

    /// Emit recorded stages via `tracing::info!`.
    /// `detail` must contain only sanitized non-secret metadata.
    pub fn finish(&self, detail: &str) {
        let Some(inner) = &self.inner else {
            return;
        };
        let total_ms = u64::try_from(inner.start.elapsed().as_millis()).unwrap_or(u64::MAX);
        let stages = inner.stages.lock();
        let mut summary = String::new();
        for (idx, (stage, elapsed)) in stages.iter().enumerate() {
            if idx > 0 {
                summary.push(' ');
            }
            let ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
            use std::fmt::Write as _;
            let _ = write!(summary, "{stage}={ms}ms");
        }
        tracing::info!(
            kind = inner.kind,
            total_ms,
            stages = %summary,
            detail = %detail,
            "playback trace"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_trace_is_a_noop() {
        let trace = PlaybackTrace::new(false, "direct");
        assert!(!trace.enabled());
        trace.mark("auth");
        trace.finish("media_file_id=1");
    }

    #[test]
    fn enabled_trace_records_stages() {
        let trace = PlaybackTrace::new(true, "direct");
        assert!(trace.enabled());
        trace.mark("auth");
        trace.mark("open");
        let count = trace
            .inner
            .as_ref()
            .map_or(0, |inner| inner.stages.lock().len());
        assert_eq!(count, 2);
        trace.finish("media_file_id=1 status=200");
    }
}
