//! Subsonic-compatible authentication, error envelope and response helpers.
//!
//! # Authentication model (and its deliberate limitation)
//!
//! Real Subsonic token auth sends `t = md5(password + salt)`; Vundabar stores
//! only Argon2 password hashes and SHA-256 API-key digests, so an md5 token can
//! never be verified without weakening credential storage. Instead every
//! `/rest/*` endpoint accepts an existing **Vundabar API key** (created under
//! Account → API keys with the `read:listen` scope, plus `write:progress` for
//! `scrobble`) through any of these transports:
//!
//! * `Authorization: Bearer vnd_...` (recommended; same as the JSON API),
//! * `?apiKey=vnd_...`,
//! * `?p=vnd_...` or `?p=enc:<hex-encoded vnd_...>` (Subsonic password mode;
//!   configure the API key as the "password" in the client),
//! * `?t=vnd_...` (some clients allow pasting a raw token; the `s` salt is
//!   ignored).
//!
//! Cookie sessions are **not** accepted on `/rest/*`: `scrobble` is a GET
//! mutation in the Subsonic protocol, so cookie auth there would be a CSRF
//! vector. When `u` is supplied it must match the API key's account username
//! (case-insensitive) so a leaked key cannot be paired with a different
//! account name. An md5-shaped `t` (32 hex chars) is rejected with Subsonic
//! error `41` explaining that a Vundabar API key must be used as the password.
//!
//! Secrets are never logged; error messages are fixed strings.

use std::collections::HashMap;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{FromRequest, Request};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};
use vundabar_types::ApiKeyScope;

use crate::auth::acl::AuthContext;
use crate::auth::api_keys::resolve_api_key;
use crate::auth::tokens::bearer_token;
use crate::state::AppState;

use vundabar_bridge_proto::{
    hex_decode_utf8, looks_like_md5_token, parse_subsonic_urlencoded, subsonic_envelope_to_xml,
};

/// Subsonic protocol version we claim compatibility with.
pub(crate) const SUBSONIC_VERSION: &str = "1.16.1";
/// Server type advertised in the envelope.
const SUBSONIC_TYPE: &str = "vundabar";

/// Subsonic error codes used by The Listen bridge.
pub(crate) const ERR_GENERIC: u32 = 0;
pub(crate) const ERR_AUTH: u32 = 40;
pub(crate) const ERR_TOKEN_UNSUPPORTED: u32 = 41;
pub(crate) const ERR_NOT_AUTHORIZED: u32 = 50;
pub(crate) const ERR_NOT_FOUND: u32 = 70;

/// A failed Subsonic response. Serialized as HTTP 200 with a `failed` envelope
/// (Subsonic clients expect protocol errors in the body, not HTTP statuses).
#[derive(Debug, Clone)]
pub(crate) struct SubsonicError {
    pub code: u32,
    pub message: String,
}

impl SubsonicError {
    pub(crate) fn new(code: u32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub(crate) fn auth() -> Self {
        Self::new(ERR_AUTH, "Wrong username or password")
    }

    pub(crate) fn token_unsupported() -> Self {
        Self::new(
            ERR_TOKEN_UNSUPPORTED,
            "Subsonic token auth is not supported; set a Vundabar API key as the password or token",
        )
    }

    pub(crate) fn not_authorized(message: &str) -> Self {
        Self::new(ERR_NOT_AUTHORIZED, message)
    }

    pub(crate) fn not_found(what: &str) -> Self {
        Self::new(ERR_NOT_FOUND, format!("{what} not found"))
    }

    pub(crate) fn invalid(message: &str) -> Self {
        Self::new(ERR_GENERIC, message)
    }
}

fn json_response(status: StatusCode, body: &Value) -> Response {
    let bytes = serde_json::to_vec(body).unwrap_or_else(|_| {
        b"{\"subsonic-response\":{\"status\":\"failed\",\"version\":\"1.16.1\",\"error\":{\"code\":0,\"message\":\"serialization failure\"}}}"
            .to_vec()
    });
    let mut response = Response::new(axum::body::Body::from(bytes));
    *response.status_mut() = status;
    if let Ok(value) = header::HeaderValue::from_str("application/json; charset=utf-8") {
        response.headers_mut().insert(header::CONTENT_TYPE, value);
    }
    response
}

/// Output format negotiated via `?f=json` (default for backwards compat) or `?f=xml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SubsonicFormat {
    #[default]
    Json,
    Xml,
}

impl SubsonicFormat {
    pub(crate) fn from_params(params: &SubsonicParams) -> Self {
        match param(params, "f").map(str::to_ascii_lowercase).as_deref() {
            Some("xml") => Self::Xml,
            _ => Self::Json,
        }
    }
}

fn envelope_response(status: StatusCode, body: &Value, format: SubsonicFormat) -> Response {
    if format == SubsonicFormat::Xml {
        let xml = subsonic_envelope_to_xml(body);
        let mut response = Response::new(axum::body::Body::from(xml));
        *response.status_mut() = status;
        if let Ok(value) = header::HeaderValue::from_str("application/xml; charset=utf-8") {
            response.headers_mut().insert(header::CONTENT_TYPE, value);
        }
        return response;
    }
    json_response(status, body)
}

impl SubsonicError {
    pub(crate) fn into_response_with_format(self, format: SubsonicFormat) -> Response {
        let body = json!({
            "subsonic-response": {
                "status": "failed",
                "version": SUBSONIC_VERSION,
                "type": SUBSONIC_TYPE,
                "openSubsonic": true,
                "error": { "code": self.code, "message": self.message },
            }
        });
        envelope_response(StatusCode::OK, &body, format)
    }
}

impl IntoResponse for SubsonicError {
    fn into_response(self) -> Response {
        self.into_response_with_format(SubsonicFormat::Json)
    }
}

/// Build a successful Subsonic envelope (`HTTP 200`) with the given payload
/// fields merged next to `status` / `version` / `type` / `serverVersion` / `openSubsonic`.
pub(crate) fn ok_envelope(state: &AppState, mut fields: Map<String, Value>) -> Json<Value> {
    fields.insert("status".to_owned(), Value::String("ok".to_owned()));
    fields.insert(
        "version".to_owned(),
        Value::String(SUBSONIC_VERSION.to_owned()),
    );
    fields.insert("type".to_owned(), Value::String(SUBSONIC_TYPE.to_owned()));
    fields.insert(
        "serverVersion".to_owned(),
        Value::String(state.version.clone()),
    );
    fields.insert("openSubsonic".to_owned(), Value::Bool(true));
    Json(json!({ "subsonic-response": Value::Object(fields) }))
}

/// Serialize a successful Subsonic response respecting `f=json` or `f=xml`.
pub(crate) fn ok_response(
    state: &AppState,
    params: &SubsonicParams,
    fields: Map<String, Value>,
) -> Response {
    let Json(value) = ok_envelope(state, fields);
    envelope_response(StatusCode::OK, &value, SubsonicFormat::from_params(params))
}

/// Query-string and/or `application/x-www-form-urlencoded` body parameters for `/rest/*`.
#[derive(Debug, Clone, Default)]
pub(crate) struct SubsonicParams(pub HashMap<String, String>);

impl SubsonicParams {
    pub(crate) fn get(&self, key: &str) -> Option<&String> {
        self.0.get(key)
    }

    pub(crate) fn format(&self) -> SubsonicFormat {
        SubsonicFormat::from_params(self)
    }
}

/// Axum extractor merging URL query params with `POST application/x-www-form-urlencoded`
/// form params (OpenSubsonic `formPost` extension).
impl<S> FromRequest<S> for SubsonicParams
where
    S: Send + Sync,
{
    type Rejection = SubsonicError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let mut map: HashMap<String, String> = HashMap::new();
        let is_post = req.method() == Method::POST;
        let query = req.uri().query().unwrap_or_default().to_owned();
        let is_form = req
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| {
                ct.to_ascii_lowercase()
                    .starts_with("application/x-www-form-urlencoded")
            });

        if is_post
            && is_form
            && let Ok(bytes) = Bytes::from_request(req, state).await
            && bytes.len() <= 256 * 1024
            && let Ok(text) = std::str::from_utf8(&bytes)
        {
            parse_subsonic_urlencoded(text, |k, v| merge_param(&mut map, k, v));
        }
        if !query.is_empty() {
            parse_subsonic_urlencoded(&query, |k, v| merge_param(&mut map, k, v));
        }
        Ok(Self(map))
    }
}

fn merge_param(map: &mut HashMap<String, String>, key: String, value: String) {
    // Multi-value params like `id=1&id=2` (used by scrobble/star/unstar) join with commas.
    if matches!(key.as_str(), "id" | "albumId" | "artistId")
        && let Some(existing) = map.get_mut(&key)
        && !existing.is_empty()
        && !value.is_empty()
    {
        existing.push(',');
        existing.push_str(&value);
        return;
    }
    map.insert(key, value);
}

/// First non-empty query parameter value (trimmed).
#[must_use]
pub(crate) fn param<'a>(params: &'a SubsonicParams, key: &str) -> Option<&'a str> {
    params
        .get(key)
        .map(String::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn hex_decode(raw: &str) -> Option<String> {
    hex_decode_utf8(raw)
}

/// Candidate credential extracted from a `/rest/*` request.
struct CredentialCandidate {
    token: String,
    from_token_param: bool,
}

fn extract_candidate(
    headers: &HeaderMap,
    params: &SubsonicParams,
) -> Result<Option<CredentialCandidate>, SubsonicError> {
    if headers.contains_key(header::AUTHORIZATION) {
        let token = bearer_token(headers)
            .ok_or_else(SubsonicError::auth)?
            .trim()
            .to_owned();
        if token.is_empty() {
            return Err(SubsonicError::auth());
        }
        return Ok(Some(CredentialCandidate {
            token,
            from_token_param: false,
        }));
    }
    if let Some(token) = param(params, "apiKey").or_else(|| param(params, "apikey")) {
        return Ok(Some(CredentialCandidate {
            token: token.to_owned(),
            from_token_param: false,
        }));
    }
    if let Some(raw) = param(params, "p") {
        let decoded = match raw.strip_prefix("enc:") {
            Some(hex) => hex_decode(hex).unwrap_or_default(),
            None => raw.to_owned(),
        };
        if decoded.is_empty() {
            return Err(SubsonicError::auth());
        }
        return Ok(Some(CredentialCandidate {
            token: decoded,
            from_token_param: false,
        }));
    }
    if let Some(token) = param(params, "t") {
        if looks_like_md5_token(token) {
            return Err(SubsonicError::token_unsupported());
        }
        return Ok(Some(CredentialCandidate {
            token: token.to_owned(),
            from_token_param: true,
        }));
    }
    Ok(None)
}

/// Resolve the Subsonic request credential to a Vundabar [`AuthContext`].
///
/// Only API keys are accepted (see the module docs). When `u` is supplied it
/// must match the key owner's username. Returns Subsonic error `40` on any
/// credential mismatch and `41` for md5 token auth.
pub(crate) async fn resolve_subsonic_auth(
    state: &AppState,
    headers: &HeaderMap,
    params: &SubsonicParams,
) -> Result<AuthContext, SubsonicError> {
    let Some(candidate) = extract_candidate(headers, params)? else {
        return Err(SubsonicError::auth());
    };
    let resolved = resolve_api_key(&state.db, &candidate.token)
        .await
        .map_err(|_| SubsonicError::auth())?;
    let Some(resolved) = resolved else {
        if candidate.from_token_param && looks_like_md5_token(&candidate.token) {
            return Err(SubsonicError::token_unsupported());
        }
        return Err(SubsonicError::auth());
    };
    if let Some(username) = param(params, "u")
        && !username.eq_ignore_ascii_case(&resolved.account.username)
    {
        return Err(SubsonicError::auth());
    }
    Ok(AuthContext::from_api_key(resolved))
}

/// Require a scope, mapping a missing scope to Subsonic error `50`.
pub(crate) fn require_scope(auth: &AuthContext, scope: ApiKeyScope) -> Result<(), SubsonicError> {
    auth.require_scope(scope).map_err(|_| {
        SubsonicError::not_authorized(&format!("API key lacks the '{}' scope", scope.as_str()))
    })
}

/// Map a Vundabar [`AppError`](crate::error::AppError) into the Subsonic error
/// envelope (404 → 70, forbidden → 50, everything else generic).
pub(crate) fn map_app_error(err: crate::error::AppError) -> SubsonicError {
    match err.code {
        vundabar_types::ErrorCode::NotFound => SubsonicError::not_found("resource"),
        vundabar_types::ErrorCode::Forbidden | vundabar_types::ErrorCode::Unauthorized => {
            SubsonicError::not_authorized("not authorized for this resource")
        }
        _ => SubsonicError::invalid("request failed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_decoding_accepts_valid_and_rejects_invalid() {
        assert_eq!(hex_decode("766e645f31").as_deref(), Some("vnd_1"));
        assert_eq!(hex_decode("766E645F31").as_deref(), Some("vnd_1"));
        assert_eq!(hex_decode("abc"), None);
        assert_eq!(hex_decode("zz"), None);
    }

    #[test]
    fn md5_shaped_tokens_are_detected() {
        assert!(looks_like_md5_token("0123456789abcdef0123456789abcdef"));
        assert!(!looks_like_md5_token("vnd_0123456789abcdef"));
        assert!(!looks_like_md5_token("short"));
    }

    #[tokio::test]
    async fn error_envelope_shape_is_stable() {
        let response = SubsonicError::auth().into_response();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap_or_default();
        let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        let inner = value
            .get("subsonic-response")
            .cloned()
            .unwrap_or(Value::Null);
        assert_eq!(inner.get("status").and_then(Value::as_str), Some("failed"));
        assert_eq!(inner.get("version").and_then(Value::as_str), Some("1.16.1"));
        assert_eq!(
            inner.pointer("/error/code").and_then(Value::as_u64),
            Some(40)
        );
    }
}
