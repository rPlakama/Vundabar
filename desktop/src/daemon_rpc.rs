//! Domain-split RPC dispatcher for the headless desktop core daemon (`daemon.sock`).

use std::sync::Arc;

use serde::Serialize;

use crate::daemon::CoreInner;
use crate::protocol::UiRequest;

/// Structured reply returned to a `daemon.sock` UI client.
pub(crate) struct RpcReply {
    pub ok: bool,
    pub message: Option<String>,
    pub payload: Option<serde_json::Value>,
}

impl RpcReply {
    pub(crate) fn ok_msg(msg: impl Into<String>) -> Self {
        Self {
            ok: true,
            message: Some(msg.into()),
            payload: None,
        }
    }

    pub(crate) fn ok_json<T: Serialize>(value: &T) -> Self {
        match serde_json::to_value(value) {
            Ok(v) => Self {
                ok: true,
                message: None,
                payload: Some(v),
            },
            Err(e) => Self::err(format!("serialize reply: {e}")),
        }
    }

    pub(crate) fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: Some(msg.into()),
            payload: None,
        }
    }

    pub(crate) fn from_res<T: Serialize, E: std::fmt::Display>(res: Result<T, E>) -> Self {
        match res {
            Ok(v) => Self::ok_json(&v),
            Err(e) => Self::err(e.to_string()),
        }
    }
}

/// Dispatch one typed [`UiRequest`] to its domain handler.
pub(crate) async fn handle_rpc(core: &Arc<CoreInner>, req: UiRequest) -> RpcReply {
    if let Some(reply) = crate::rpc_auth::handle_auth(core, &req).await {
        return reply;
    }
    if let Some(reply) = crate::rpc_watch::handle_watch(core, &req).await {
        return reply;
    }
    if let Some(reply) = crate::rpc_read::handle_read(core, &req).await {
        return reply;
    }
    if let Some(reply) = crate::rpc_admin::handle_admin(core, &req).await {
        return reply;
    }
    RpcReply::err("unhandled rpc request")
}
