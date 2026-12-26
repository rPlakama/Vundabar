//! Zero-cost startup phase tracing (`VUNDABAR_STARTUP_TRACE=1`).
//!
//! When unset, every [`mark`] call is a single cached boolean check. When set,
//! process-relative timestamps are emitted to `stderr` so startup regressions
//! are immediately measurable.

use std::env;
use std::sync::OnceLock;
use std::time::Instant;

static ENABLED: OnceLock<bool> = OnceLock::new();
static EPOCH: OnceLock<Instant> = OnceLock::new();

fn is_enabled() -> bool {
    *ENABLED.get_or_init(|| {
        env::var("VUNDABAR_STARTUP_TRACE")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false)
    })
}

/// Record a startup phase marker on `stderr` when `VUNDABAR_STARTUP_TRACE=1`.
pub fn mark(phase: &str) {
    if !is_enabled() {
        return;
    }
    let start = EPOCH.get_or_init(Instant::now);
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    eprintln!("[startup +{elapsed_ms:7.2}ms] {phase}");
}
