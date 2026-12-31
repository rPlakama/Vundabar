//! `vundabar-internal` binary entry point.

#![forbid(unsafe_code)]

use vundabar_bridge_proto::runtime::{init_tracing, shutdown_signal};
use vundabar_internal::config::InternalConfig;

#[tokio::main]
async fn main() {
    if let Err(err) = run().await {
        eprintln!("vundabar-internal: fatal: {err:#}");
        std::process::exit(1);
    }
}

async fn run() -> anyhow::Result<()> {
    init_tracing("info");
    let config = InternalConfig::load().map_err(|e| anyhow::anyhow!("config error: {e}"))?;
    vundabar_internal::serve(config, shutdown_signal()).await?;
    Ok(())
}
