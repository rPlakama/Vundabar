//! `vundabar-external`: untrusted, stateless, diskless, pure-Rust HTTP edge
//! bridge translating strictly allowlisted routes to closed IPC enum frames
//! sent over `ext.sock` to `vundabar-internal`.

#![forbid(unsafe_code)]

pub mod admin_routes;
pub mod config;
pub mod http;
pub mod ipc;
pub mod routes;
pub mod subsonic;

use std::future::Future;
use std::sync::Arc;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::middleware::from_fn_with_state;
use vundabar_bridge_proto::bind_group_socket_locked;

use crate::config::{ExternalConfig, ListenMode};
use crate::http::{IpRateLimiter, MAX_REQUEST_BODY_BYTES, harden_middleware};
use crate::ipc::BridgeClient;

/// Shared stateless runtime state for the edge HTTP router.
pub struct EdgeState {
    pub bridge: BridgeClient,
    pub ip_limiter: IpRateLimiter,
    pub trust_x_real_ip: bool,
}

/// Build the hardened Axum application for `vundabar-external`.
pub fn build_app(config: &ExternalConfig) -> Router {
    let state = Arc::new(EdgeState {
        bridge: BridgeClient::new(config.ext_socket.clone(), config.rpc_timeout_secs),
        ip_limiter: IpRateLimiter::new(config.rate_limit_rpm, config.rate_limit_burst),
        trust_x_real_ip: config.trust_x_real_ip,
    });
    routes::router(Arc::clone(&state), config.allow_admin)
        .layer(DefaultBodyLimit::max(MAX_REQUEST_BODY_BYTES))
        .layer(from_fn_with_state(state, harden_middleware))
}

/// Serve `vundabar-external` according to `config.listen` until `shutdown` resolves.
pub async fn serve(
    config: ExternalConfig,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let app = build_app(&config);
    match config.listen {
        ListenMode::Unix { socket, mode } => {
            let (listener, _lock) = bind_group_socket_locked(&socket, mode)?;
            tracing::info!(
                http_socket = %socket.display(),
                ext_socket = %config.ext_socket.display(),
                "vundabar-external listening on unix socket"
            );
            axum::serve(listener, app)
                .with_graceful_shutdown(shutdown)
                .await?;
            let _ = std::fs::remove_file(&socket);
        }
        ListenMode::Tcp { bind_addr } => {
            let listener = tokio::net::TcpListener::bind(bind_addr).await?;
            let local = listener.local_addr()?;
            tracing::info!(
                bind_addr = %local,
                ext_socket = %config.ext_socket.display(),
                "vundabar-external listening on TCP"
            );
            axum::serve(listener, app)
                .with_graceful_shutdown(shutdown)
                .await?;
        }
    }
    Ok(())
}
