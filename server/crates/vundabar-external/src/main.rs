//! `vundabar-external` binary entry point.

#![forbid(unsafe_code)]

use vundabar_bridge_proto::runtime::{init_tracing, shutdown_signal};
use vundabar_external::config::ExternalConfig;

#[tokio::main]
async fn main() {
    if let Err(err) = run().await {
        eprintln!("vundabar-external: fatal: {err:#}");
        std::process::exit(1);
    }
}

async fn run() -> anyhow::Result<()> {
    init_tracing("info");
    let config = ExternalConfig::load().map_err(|e| anyhow::anyhow!("config error: {e}"))?;
    vundabar_external::serve(config, shutdown_signal()).await?;
    Ok(())
}
