//! Shared runtime bootstrap helpers (`tracing` initialization and graceful
//! `SIGINT`/`SIGTERM` shutdown signals) for Vundabar binaries.
//!
//! Enabled only when the optional `runtime` feature is turned on so pure
//! protocol/library consumers never pull in `tracing-subscriber` or
//! `tokio/signal`.

use std::future::Future;
use std::pin::pin;
use std::task::Poll;

use tracing_subscriber::EnvFilter;

/// Initialize a stderr `tracing` subscriber from `VUNDABAR_LOG`, falling back
/// to `default_filter` when unset or invalid. Safe to call multiple times
/// (subsequent calls are ignored).
pub fn init_tracing(default_filter: &str) {
    let filter = std::env::var("VUNDABAR_LOG").unwrap_or_else(|_| default_filter.to_owned());
    let env_filter = EnvFilter::try_new(&filter)
        .or_else(|_| EnvFilter::try_new(default_filter))
        .unwrap_or_default();
    let _ = tracing_subscriber::fmt()
        .with_env_filter(env_filter)
        .with_target(false)
        .with_writer(std::io::stderr)
        .try_init();
}

/// Wait until `SIGINT` (`Ctrl+C`) or `SIGTERM` is received.
pub async fn shutdown_signal() {
    let mut ctrl_c = pin!(async {
        let _ = tokio::signal::ctrl_c().await;
    });
    let mut terminate = pin!(async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    });
    std::future::poll_fn(|cx| {
        if ctrl_c.as_mut().poll(cx).is_ready() || terminate.as_mut().poll(cx).is_ready() {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
}
