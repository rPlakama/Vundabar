//! Listen backend test suite: scanner idempotency/prune/cancel/read-only,
//! catalog + detail + ACL, Range/HEAD streaming, progress/history/likes,
//! search and the Subsonic bridge.
//!
//! Everything runs in-process against the production `build_state` +
//! `build_app` path with temp storage dirs and synthetic FLAC fixtures written
//! at test time (the repository ships no audio binaries).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test assertions and fixture setup"
)]

mod api;
mod fixtures;
mod progress;
mod scan;
mod search;
mod stream;
mod subsonic;
mod subsonic_stream;
mod support;
