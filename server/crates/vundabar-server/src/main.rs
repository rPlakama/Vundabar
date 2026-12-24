//! Vundabar server binary entry point.
//!
//! Startup phases: load+validate config → open databases + apply migrations →
//! seed settings/declarative libraries → build services → bind TCP → serve with
//! graceful SIGTERM/SIGINT shutdown that TRUNCATE-checkpoints both WALs.

use std::sync::Arc;

use anyhow::Context;
use tracing_subscriber::EnvFilter;
use vundabar_server::config::Config;
use vundabar_server::startup_trace::StartupTrace;
use vundabar_server::{build_app, build_state};

#[tokio::main]
async fn main() {
    if let Err(err) = run().await {
        eprintln!("vundabar-server: fatal: {err:#}");
        std::process::exit(1);
    }
}

async fn run() -> anyhow::Result<()> {
    init_tracing();
    let trace = StartupTrace::from_env();
    let config = Config::load().map_err(|e| anyhow::anyhow!("configuration error: {e}"))?;
    let bind_addr = config.bind_addr;
    trace.mark("config_loaded");

    let state = build_state(config, &trace).await?;
    // Periodic scheduled-task runner (library scans, trickplay, cache
    // cleanup). Tests build `AppState` directly and never start the scheduler.
    vundabar_server::admin::tasks::spawn_scheduler(Arc::clone(&state));
    let app = build_app(Arc::clone(&state));
    let listener = tokio::net::TcpListener::bind(bind_addr)
        .await
        .with_context(|| format!("bind {bind_addr}"))?;
    let local = listener.local_addr().context("read bound address")?;
    trace.mark("listening");
    eprintln!(
        "vundabar-server {} ({}) listening on http://{}",
        state.version, state.git_rev, local
    );

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .context("serve HTTP")?;
    trace.mark("shutdown_signal");
    state.db.shutdown().await;
    trace.mark("shutdown_complete");
    Ok(())
}

fn init_tracing() {
    let filter = std::env::var("VUNDABAR_LOG").unwrap_or_else(|_| "info".to_owned());
    let env_filter = EnvFilter::try_new(&filter).unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(env_filter)
        .with_target(false)
        .with_writer(std::io::stderr)
        .try_init();
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
