//! `vundabar-internal`: pure-Rust `AF_UNIX`-only policy airlock daemon.
//!
//! Sits between the untrusted `vundabar-external` HTTP edge and
//! `vundabar-server`'s narrow internal RPC socket. Enforces `SO_PEERCRED`,
//! opt-in external API-key verification (short-TTL SHA-256 cache), hard admin
//! denial, write gating, rate limiting, concurrent stream caps, and DTO
//! sanitization (`root_path` removal).

#![forbid(unsafe_code)]

pub mod auth_cache;
pub mod config;
pub mod policy;
pub mod sanitize;

use std::future::Future;
use std::sync::Arc;
use std::time::Instant;

use tokio::net::UnixStream;
use vundabar_bridge_proto::{
    CONTROL_FRAME_TIMEOUT, ExternalEnvelope, ExternalError, InternalRpcRequest,
    InternalRpcResponse, MAX_STREAM_CHUNK_BYTES, RpcResponse, STREAM_CHUNK_TIMEOUT,
    is_valid_bearer_token_format, read_control_frame_timeout, read_stream_chunk_into_timeout,
    serve_unix_listener, write_control_frame_timeout, write_protocol_error,
    write_stream_chunk_timeout, write_stream_eof_timeout,
};

use crate::auth_cache::AuthCache;
use crate::config::InternalConfig;
use crate::policy::{PolicyEngine, StreamPermit};
use crate::sanitize::sanitize_response;

const MAX_CONCURRENT_CONNECTIONS: usize = 64;

struct AirlockState {
    config: InternalConfig,
    auth_cache: AuthCache,
    policy: PolicyEngine,
}

/// Run the airlock listener on `config.ext_socket` until `shutdown` resolves.
pub async fn serve(
    config: InternalConfig,
    shutdown: impl Future<Output = ()>,
) -> std::io::Result<()> {
    let ext_socket = config.ext_socket.clone();
    let peer_uid = config.external_peer_uid;
    tracing::info!(
        ext_socket = %ext_socket.display(),
        peer_uid,
        allow_writes = config.allow_writes,
        allow_subprocesses = config.allow_subprocesses,
        allow_admin = config.allow_admin,
        "vundabar-internal airlock ready"
    );
    let state = Arc::new(AirlockState {
        auth_cache: AuthCache::new(
            config.auth_cache_ttl_secs,
            config.auth_cache_max_entries,
            config.allow_admin,
        ),
        policy: PolicyEngine::new(&config),
        config,
    });
    serve_unix_listener(
        &ext_socket,
        0o660,
        peer_uid,
        MAX_CONCURRENT_CONNECTIONS,
        shutdown,
        move |stream| {
            let state = Arc::clone(&state);
            async move {
                handle_edge_connection(state, stream).await;
            }
        },
    )
    .await
}

async fn send_edge_error(edge: &mut UnixStream, err: ExternalError) {
    let _ =
        write_control_frame_timeout(edge, &RpcResponse::Error(err), CONTROL_FRAME_TIMEOUT).await;
}

async fn handle_edge_connection(state: Arc<AirlockState>, mut edge: UnixStream) {
    let started = Instant::now();
    let mut envelope: ExternalEnvelope =
        match read_control_frame_timeout(&mut edge, CONTROL_FRAME_TIMEOUT).await {
            Ok(env) => env,
            Err(err) => {
                let msg = format!("invalid envelope: {err}");
                let _ = write_protocol_error(&mut edge, &ExternalError::bad_request(msg)).await;
                return;
            }
        };
    let op = envelope.request.op_name();

    let (caller, _stream_permit): (Option<_>, Option<StreamPermit>) =
        if !envelope.request.requires_auth() {
            (None, None)
        } else {
            let Some(raw_token) = envelope.bearer_token.take() else {
                send_edge_error(
                    &mut edge,
                    ExternalError::unauthorized("missing bearer credential"),
                )
                .await;
                return;
            };
            if !is_valid_bearer_token_format(&raw_token) {
                send_edge_error(
                    &mut edge,
                    ExternalError::unauthorized("malformed bearer credential"),
                )
                .await;
                return;
            }
            let auth = match state
                .auth_cache
                .verify(&state.config.internal_rpc_socket, &raw_token)
                .await
            {
                Ok(a) => a,
                Err(err) => {
                    tracing::info!(
                        op,
                        status = err.status,
                        latency_ms = started.elapsed().as_millis() as u64,
                        "bridge auth denied"
                    );
                    send_edge_error(&mut edge, err).await;
                    return;
                }
            };
            // Drop plaintext token immediately after hashing/verification.
            drop(raw_token);

            if let Err(err) = state
                .policy
                .check_and_normalize(&auth.caller, &mut envelope.request)
            {
                tracing::info!(
                    account_id = auth.caller.account_id,
                    key_id = auth.caller.key_id,
                    op,
                    status = err.status,
                    latency_ms = started.elapsed().as_millis() as u64,
                    "bridge policy denied"
                );
                send_edge_error(&mut edge, err).await;
                return;
            }

            let permit = if envelope.request.is_media() {
                match state.policy.acquire_stream_permit(auth.caller.account_id) {
                    Ok(p) => Some(p),
                    Err(err) => {
                        send_edge_error(&mut edge, err).await;
                        return;
                    }
                }
            } else {
                None
            };
            (Some(auth.caller.clone()), permit)
        };

    let account_id = caller.as_ref().map(|c| c.account_id);
    let key_id = caller.as_ref().map(|c| c.key_id);

    let mut core = match UnixStream::connect(&state.config.internal_rpc_socket).await {
        Ok(s) => s,
        Err(_) => {
            send_edge_error(
                &mut edge,
                ExternalError::service_unavailable("core server unavailable"),
            )
            .await;
            return;
        }
    };
    let is_admin_op = envelope.request.is_admin();
    let core_req = InternalRpcRequest::Call {
        caller,
        request: Box::new(envelope.request),
    };
    if write_control_frame_timeout(&mut core, &core_req, CONTROL_FRAME_TIMEOUT)
        .await
        .is_err()
    {
        send_edge_error(
            &mut edge,
            ExternalError::service_unavailable("core RPC write failed"),
        )
        .await;
        return;
    }

    let core_resp: InternalRpcResponse =
        match read_control_frame_timeout(&mut core, CONTROL_FRAME_TIMEOUT).await {
            Ok(r) => r,
            Err(_) => {
                send_edge_error(
                    &mut edge,
                    ExternalError::service_unavailable("core RPC read failed"),
                )
                .await;
                return;
            }
        };

    let mut resp = match core_resp {
        InternalRpcResponse::Call(r) => r,
        InternalRpcResponse::AuthCheck(_) => {
            RpcResponse::Error(ExternalError::internal("unexpected RPC response"))
        }
    };
    sanitize_response(&mut resp, is_admin_op && state.config.allow_admin);

    let status = match &resp {
        RpcResponse::Json(j) => j.status,
        RpcResponse::Error(e) => e.status,
        RpcResponse::StreamStart(s) => s.status,
    };
    let is_stream = matches!(resp, RpcResponse::StreamStart(_));

    if write_control_frame_timeout(&mut edge, &resp, CONTROL_FRAME_TIMEOUT)
        .await
        .is_err()
    {
        return;
    }

    if is_stream {
        let mut chunk_buf = Vec::with_capacity(MAX_STREAM_CHUNK_BYTES);
        while let Ok(true) =
            read_stream_chunk_into_timeout(&mut core, &mut chunk_buf, STREAM_CHUNK_TIMEOUT).await
        {
            if write_stream_chunk_timeout(&mut edge, &chunk_buf, STREAM_CHUNK_TIMEOUT)
                .await
                .is_err()
            {
                return;
            }
        }
        let _ = write_stream_eof_timeout(&mut edge, CONTROL_FRAME_TIMEOUT).await;
    }

    tracing::info!(
        account_id = account_id.unwrap_or(0),
        key_id = key_id.unwrap_or(0),
        op,
        status,
        latency_ms = started.elapsed().as_millis() as u64,
        "bridge rpc handled"
    );
}
