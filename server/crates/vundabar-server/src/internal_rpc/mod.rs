//! Narrow internal Unix domain socket RPC listener for `vundabar-internal`.
//!
//! Security invariants:
//! * Protected by `SO_PEERCRED` (`verify_peer_uid`) on every accepted stream.
//! * Only speaks the closed [`InternalRpcRequest`] enum (`AuthCheck` and `Call`).
//! * Never exposes `/admin/*`, `/auth/*`, AO3, metadata identify, cover-proxy,
//!   or translation routes.
//! * Never constructs `AccountRole::Admin`.
//! * Defaults to `internal_rpc_allow_subprocesses = false` (cache/direct-play only).

mod admin_dispatch;
mod auth_rpc;
mod dispatch;
mod stream;

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

use tokio::net::UnixStream;
use vundabar_bridge_proto::{
    CONTROL_FRAME_TIMEOUT, ExternalError, InternalRpcRequest, InternalRpcResponse,
    read_control_frame_timeout, serve_unix_listener, write_control_frame_timeout,
    write_protocol_error,
};

use crate::state::AppState;

const MAX_CONCURRENT_RPC_CONNECTIONS: usize = 64;

pub(crate) fn json_ok<T: serde::Serialize>(
    value: T,
) -> crate::error::AppResult<vundabar_bridge_proto::ExternalJsonResponse> {
    let body = serde_json::to_value(value)
        .map_err(|_| crate::error::AppError::internal("encode error"))?;
    Ok(vundabar_bridge_proto::ExternalJsonResponse { status: 200, body })
}

/// Serve internal RPC connections until `shutdown` resolves.
pub async fn serve_internal_rpc(
    state: Arc<AppState>,
    socket_path: PathBuf,
    expected_peer_uid: u32,
    shutdown: impl Future<Output = ()>,
) -> std::io::Result<()> {
    tracing::info!(
        socket = %socket_path.display(),
        peer_uid = expected_peer_uid,
        allow_subprocesses = state.config.internal_rpc_allow_subprocesses,
        allow_admin = state.config.internal_rpc_allow_admin,
        "internal RPC listener ready"
    );
    serve_unix_listener(
        &socket_path,
        0o660,
        expected_peer_uid,
        MAX_CONCURRENT_RPC_CONNECTIONS,
        shutdown,
        move |stream| {
            let state = Arc::clone(&state);
            async move {
                handle_connection(state, stream).await;
            }
        },
    )
    .await
}

async fn handle_connection(state: Arc<AppState>, mut stream: UnixStream) {
    let request: InternalRpcRequest =
        match read_control_frame_timeout(&mut stream, CONTROL_FRAME_TIMEOUT).await {
            Ok(req) => req,
            Err(err) => {
                tracing::debug!(error = %err, "internal RPC failed to read request frame");
                let _ = write_protocol_error(
                    &mut stream,
                    &ExternalError::bad_request(format!("invalid RPC frame: {err}")),
                )
                .await;
                return;
            }
        };

    match request {
        InternalRpcRequest::AuthCheck(check) => {
            let result = auth_rpc::handle_auth_check(&state, check).await;
            let resp = InternalRpcResponse::AuthCheck(result);
            let _ = write_control_frame_timeout(&mut stream, &resp, CONTROL_FRAME_TIMEOUT).await;
        }
        InternalRpcRequest::Call { caller, request } => {
            dispatch::handle_call(state, caller, *request, &mut stream).await;
        }
    }
}
