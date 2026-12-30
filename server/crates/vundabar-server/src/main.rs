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
    let internal_rpc_cfg = state
        .config
        .internal_rpc_socket
        .clone()
        .zip(state.config.internal_rpc_peer_uid);
    // Periodic scheduled-task runner (library scans, trickplay, cache
    // cleanup). Tests build `AppState` directly and never start the scheduler.
    vundabar_server::admin::tasks::spawn_scheduler(Arc::clone(&state));
    let app = build_app(Arc::clone(&state));
    let listener = tokio::net::TcpListener::bind(bind_addr)
        .await
        .with_context(|| format!("bind {bind_addr}"))?;
    vundabar_server::watch::playback::linux_io::apply_listener_fastopen(&listener);
    let local = listener.local_addr().context("read bound address")?;
    let listener = LowLatencyListener(listener);
    trace.mark("listening");
    eprintln!(
        "vundabar-server {} ({}) listening on http://{}",
        state.version, state.git_rev, local
    );

    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let rpc_task = internal_rpc_cfg.map(|(sock_path, peer_uid)| {
        let rpc_state = Arc::clone(&state);
        let mut rx = shutdown_rx;
        tokio::spawn(async move {
            let stop = async move {
                while !*rx.borrow() {
                    if rx.changed().await.is_err() {
                        break;
                    }
                }
            };
            if let Err(err) = vundabar_server::internal_rpc::serve_internal_rpc(
                rpc_state, sock_path, peer_uid, stop,
            )
            .await
            {
                tracing::error!(error = %err, "internal RPC listener exited with error");
            }
        })
    });

    let make_service = tower::service_fn(
        move |stream: axum::serve::IncomingStream<'_, LowLatencyListener>| {
            let svc = app
                .clone()
                .layer(axum::Extension(axum::extract::ConnectInfo(
                    *stream.remote_addr(),
                )));
            std::future::ready(Ok::<_, std::convert::Infallible>(svc))
        },
    );

    axum::serve(listener, make_service)
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            let _ = shutdown_tx.send(true);
        })
        .await
        .context("serve HTTP")?;
    if let Some(task) = rpc_task {
        let _ = task.await;
    }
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

struct LowLatencyListener(tokio::net::TcpListener);

impl axum::serve::Listener for LowLatencyListener {
    type Io = tokio::net::TcpStream;
    type Addr = std::net::SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        let (stream, addr) =
            <tokio::net::TcpListener as axum::serve::Listener>::accept(&mut self.0).await;
        vundabar_server::watch::playback::linux_io::apply_tcp_low_latency(&stream);
        (stream, addr)
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        self.0.local_addr()
    }
}
