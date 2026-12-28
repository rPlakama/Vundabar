//! `vundabar-internal` binary entry point.

#![forbid(unsafe_code)]

use tracing_subscriber::EnvFilter;
use vundabar_internal::config::InternalConfig;

#[tokio::main]
async fn main() {
    if let Err(err) = run().await {
        eprintln!("vundabar-internal: fatal: {err:#}");
        std::process::exit(1);
    }
}

async fn run() -> anyhow::Result<()> {
    init_tracing();
    let config = InternalConfig::load().map_err(|e| anyhow::anyhow!("config error: {e}"))?;
    vundabar_internal::serve(config, shutdown_signal()).await?;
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
