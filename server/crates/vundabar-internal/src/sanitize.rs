//! Response sanitization inside `vundabar-internal`.
//!
//! Strips `root_path` from every JSON payload and masks unexpected 500 error
//! messages before they ever reach the internet-facing edge process.

use vundabar_bridge_proto::{ExternalError, RpcResponse, strip_library_root_path};

/// Sanitize a control response before forwarding it over `ext.sock`.
/// `preserve_root_path` is true only for opt-in admin library endpoints.
pub fn sanitize_response(resp: &mut RpcResponse, preserve_root_path: bool) {
    match resp {
        RpcResponse::Json(json) => {
            if !preserve_root_path {
                strip_library_root_path(&mut json.body);
            }
        }
        RpcResponse::Error(err) => {
            if err.status >= 500 && err.status != 503 {
                *err = ExternalError::internal("internal server error");
            }
        }
        RpcResponse::StreamStart(_) => {}
    }
}
