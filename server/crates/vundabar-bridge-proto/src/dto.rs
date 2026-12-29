//! Sanitized public DTOs and internal RPC envelopes.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use vundabar_types::{
    AccountDto, AccountRole, ApiKeyScope, ErrorCode, LibraryDto, LibraryKind, MediaSpace,
};

use crate::protocol::ExternalRequest;

/// Public library descriptor mirroring `LibraryDto` **without `root_path`** so
/// host filesystem layout is never disclosed across the external bridge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicLibraryDto {
    pub id: i64,
    pub name: String,
    pub space: MediaSpace,
    pub kind: LibraryKind,
    pub options: Value,
    pub declarative: bool,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_count: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
}

impl From<LibraryDto> for PublicLibraryDto {
    fn from(lib: LibraryDto) -> Self {
        Self {
            id: lib.id,
            name: lib.name,
            space: lib.space,
            kind: lib.kind,
            options: lib.options,
            declarative: lib.declarative,
            created_at: lib.created_at,
            entry_count: lib.entry_count,
            cover_url: lib.cover_url,
        }
    }
}

/// Recursively remove every `"root_path"` field from a JSON payload as a
/// defense-in-depth sanitizer in `vundabar-internal`.
pub fn strip_library_root_path(value: &mut Value) {
    match value {
        Value::Object(map) => {
            let _ = map.remove("root_path");
            for v in map.values_mut() {
                strip_library_root_path(v);
            }
        }
        Value::Array(items) => {
            for item in items {
                strip_library_root_path(item);
            }
        }
        _ => {}
    }
}

/// Structured, safe error envelope returned across the bridge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalError {
    pub status: u16,
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_range: Option<String>,
}

impl ExternalError {
    #[must_use]
    pub fn new(status: u16, code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            status,
            code: code.into(),
            message: message.into(),
            content_range: None,
        }
    }

    #[must_use]
    pub fn from_code(code: ErrorCode, message: impl Into<String>) -> Self {
        Self::new(code.status(), code.as_str(), message)
    }

    #[must_use]
    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::from_code(ErrorCode::BadRequest, message)
    }

    #[must_use]
    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::from_code(ErrorCode::Unauthorized, message)
    }

    #[must_use]
    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::from_code(ErrorCode::Forbidden, message)
    }

    #[must_use]
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::from_code(ErrorCode::NotFound, message)
    }

    #[must_use]
    pub fn rate_limited(message: impl Into<String>) -> Self {
        Self::from_code(ErrorCode::RateLimited, message)
    }

    #[must_use]
    pub fn internal(message: impl Into<String>) -> Self {
        Self::from_code(ErrorCode::Internal, message)
    }

    #[must_use]
    pub fn service_unavailable(message: impl Into<String>) -> Self {
        Self::from_code(ErrorCode::ServiceUnavailable, message)
    }

    #[must_use]
    pub fn payload_too_large(message: impl Into<String>) -> Self {
        Self::from_code(ErrorCode::PayloadTooLarge, message)
    }
}

/// JSON response payload from `vundabar-server` / `vundabar-internal`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExternalJsonResponse {
    pub status: u16,
    pub body: Value,
}

/// Phase-1 control header for streaming binary/media responses.
/// Followed immediately on the socket by `[u32 BE len][bytes]` chunks (`0` = EOF).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamHeader {
    pub status: u16,
    pub content_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_length: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_range: Option<String>,
    #[serde(default)]
    pub accept_ranges: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_control: Option<String>,
}

/// Response sent over `ext.sock` (airlock -> edge) and wrapped over `internal.sock`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum RpcResponse {
    Json(ExternalJsonResponse),
    Error(ExternalError),
    StreamStart(StreamHeader),
}

/// Auth-lookup request sent from `vundabar-internal` to `vundabar-server`.
/// Plaintext bearer tokens never cross `internal.sock`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InternalAuthCheckRequest {
    pub token_sha256: [u8; 32],
}

/// Auth-lookup response from `vundabar-server` to `vundabar-internal`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InternalAuthCheckResponse {
    pub key_id: i64,
    pub account: AccountDto,
    pub allow_external: bool,
    pub scopes: Vec<ApiKeyScope>,
    pub watch_library_ids: Vec<i64>,
    pub read_library_ids: Vec<i64>,
}

/// Verified caller identity attached by `vundabar-internal` when dispatching
/// an authorized `ExternalRequest` to `vundabar-server`.
///
/// `vundabar-server` only honors `AccountRole::Admin` when
/// `internal_rpc_allow_admin` is explicitly enabled AND the caller carries
/// `ApiKeyScope::Admin`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedCaller {
    pub key_id: i64,
    pub account_id: i64,
    pub username: String,
    pub role: AccountRole,
    pub scopes: Vec<ApiKeyScope>,
}

/// Closed RPC request envelope accepted on `vundabar-server`'s `internal.sock`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum InternalRpcRequest {
    AuthCheck(InternalAuthCheckRequest),
    Call {
        caller: Option<VerifiedCaller>,
        request: Box<ExternalRequest>,
    },
}

/// Closed RPC response envelope returned from `vundabar-server`'s `internal.sock`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum InternalRpcResponse {
    AuthCheck(Option<InternalAuthCheckResponse>),
    Call(RpcResponse),
}

/// Encode a 32-byte SHA-256 digest as lowercase 64-character hex.
#[must_use]
pub fn hex_encode_32(bytes: &[u8; 32]) -> String {
    const LUT: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for &b in bytes {
        out.push(char::from(LUT[usize::from(b >> 4)]));
        out.push(char::from(LUT[usize::from(b & 0x0f)]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn strip_root_path_removes_nested_fields() {
        let mut val = json!({
            "libraries": [
                { "id": 1, "name": "Anime", "root_path": "/secret/path" }
            ],
            "root_path": "/top/secret"
        });
        strip_library_root_path(&mut val);
        assert!(val.get("root_path").is_none());
        let libs = val.get("libraries").and_then(Value::as_array);
        assert_eq!(
            libs.and_then(|a| a.first())
                .and_then(|v| v.get("root_path")),
            None
        );
    }

    #[test]
    fn hex_encode_produces_lowercase_64_chars() {
        let mut bytes = [0u8; 32];
        bytes[0] = 0xab;
        bytes[31] = 0x0f;
        let hex = hex_encode_32(&bytes);
        assert_eq!(hex.len(), 64);
        assert!(hex.starts_with("ab"));
        assert!(hex.ends_with("0f"));
    }

    #[test]
    fn external_error_constructors_match_error_codes() {
        let cases = [
            (ExternalError::bad_request("m"), ErrorCode::BadRequest),
            (ExternalError::unauthorized("m"), ErrorCode::Unauthorized),
            (ExternalError::forbidden("m"), ErrorCode::Forbidden),
            (ExternalError::not_found("m"), ErrorCode::NotFound),
            (ExternalError::rate_limited("m"), ErrorCode::RateLimited),
            (ExternalError::internal("m"), ErrorCode::Internal),
            (
                ExternalError::service_unavailable("m"),
                ErrorCode::ServiceUnavailable,
            ),
            (
                ExternalError::payload_too_large("m"),
                ErrorCode::PayloadTooLarge,
            ),
        ];
        for (err, code) in cases {
            assert_eq!(err.status, code.status());
            assert_eq!(err.code, code.as_str());
            assert_eq!(err.content_range, None);
        }
        assert_eq!(
            ExternalError::from_code(ErrorCode::Conflict, "conflict"),
            ExternalError::new(409, "conflict", "conflict")
        );
    }
}
