//! HTTP hardening middleware, security headers, pre-IPC token validation,
//! path-traversal rejection, and lightweight per-IP token bucket limiting.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::json;
use vundabar_bridge_proto::{
    ExternalError, ExternalRequest, KeyedRateLimiter, is_valid_bearer_token_format,
};

use crate::EdgeState;

/// Hard maximum HTTP request body size (64 KiB).
pub const MAX_REQUEST_BODY_BYTES: usize = 64 * 1024;

const MAX_IP_BUCKETS: usize = 4096;

/// Bounded in-memory per-IP rate limiter absorbing unauthenticated floods
/// before they ever touch `vundabar-internal`.
pub struct IpRateLimiter(KeyedRateLimiter<String>);

impl IpRateLimiter {
    #[must_use]
    pub fn new(rpm: u32, burst: u32) -> Self {
        Self(KeyedRateLimiter::new(rpm, burst, MAX_IP_BUCKETS))
    }

    #[must_use]
    pub fn allow(&self, key: &str) -> bool {
        self.0.allow(key.to_owned())
    }
}

/// Forward a Bearer-authenticated JSON RPC request to `vundabar-internal`.
pub(crate) async fn forward_json(
    state: Arc<EdgeState>,
    headers: HeaderMap,
    req: ExternalRequest,
) -> Response {
    let token = match extract_bearer_token(&headers) {
        Ok(t) => t,
        Err(e) => return error_response(&e),
    };
    state.bridge.call_json(Some(token), req).await
}

/// Forward a Bearer-authenticated streaming RPC request to `vundabar-internal`.
pub(crate) async fn forward_stream(
    state: Arc<EdgeState>,
    headers: HeaderMap,
    req: ExternalRequest,
) -> Response {
    let token = match extract_bearer_token(&headers) {
        Ok(t) => t,
        Err(e) => return error_response(&e),
    };
    state.bridge.call_stream(Some(token), req).await
}

/// Convert an [`ExternalError`] into the standard JSON error envelope response.
#[must_use]
pub fn error_response(err: &ExternalError) -> Response {
    let status = StatusCode::from_u16(err.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let body = json!({
        "error": {
            "code": err.code,
            "message": err.message,
        }
    });
    let mut resp = (status, Json(body)).into_response();
    if let Some(cr) = &err.content_range
        && let Ok(val) = HeaderValue::from_str(cr)
    {
        resp.headers_mut().insert(header::CONTENT_RANGE, val);
    }
    resp
}

/// Extract and validate `Authorization: Bearer vnd_...` locally before IPC.
/// Rejects missing headers, malformed tokens, and any `Cookie`-only request.
pub fn extract_bearer_token(headers: &HeaderMap) -> Result<String, ExternalError> {
    let Some(raw) = headers.get(header::AUTHORIZATION) else {
        return Err(ExternalError::unauthorized("missing bearer token"));
    };
    let Ok(text) = raw.to_str() else {
        return Err(ExternalError::unauthorized("invalid authorization header"));
    };
    let Some(token) = text
        .strip_prefix("Bearer ")
        .or_else(|| text.strip_prefix("bearer "))
    else {
        return Err(ExternalError::unauthorized(
            "bearer authentication required",
        ));
    };
    let trimmed = token.trim();
    if !is_valid_bearer_token_format(trimmed) {
        return Err(ExternalError::unauthorized("malformed bearer token"));
    }
    Ok(trimmed.to_owned())
}

/// Reject path traversal / encoded-slash smuggling before routing or IPC.
fn has_suspicious_uri(uri: &str) -> bool {
    let lower = uri.to_ascii_lowercase();
    lower.contains("..")
        || lower.contains("%2e")
        || lower.contains("%2f")
        || lower.contains("%5c")
        || lower.contains('\\')
        || lower.contains('\0')
        || lower.contains("%00")
}

/// Global hardening middleware applied to every edge HTTP request.
pub async fn harden_middleware(
    State(state): State<Arc<EdgeState>>,
    req: Request,
    next: Next,
) -> Response {
    let raw_path = req.uri().path();
    let raw_query = req.uri().query().unwrap_or("");
    if has_suspicious_uri(raw_path) || has_suspicious_uri(raw_query) {
        let mut resp = error_response(&ExternalError::bad_request("invalid request path"));
        apply_security_headers(&mut resp);
        return resp;
    }

    let client_ip = if state.trust_x_real_ip {
        req.headers()
            .get("x-real-ip")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("unix")
    } else {
        "direct"
    };
    if !state.ip_limiter.allow(client_ip) {
        let mut resp = error_response(&ExternalError::rate_limited("rate limit exceeded"));
        apply_security_headers(&mut resp);
        return resp;
    }

    let mut resp = next.run(req).await;
    apply_security_headers(&mut resp);
    resp
}

fn apply_security_headers(resp: &mut Response) {
    let headers = resp.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    // Default JSON responses to no-store; never emit permissive CORS headers.
    let is_json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.contains("application/json"));
    if is_json && !headers.contains_key(header::CACHE_CONTROL) {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
}
