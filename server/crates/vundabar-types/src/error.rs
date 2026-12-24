//! Typed API error envelope shared by every `/api/v1/*` route.
//!
//! Every non-2xx JSON API response has the shape:
//! `{ "error": { "code": "...", "message": "...", "details": ... } }`.
//! The Web client normalizes this envelope in `core/api.js`.

use serde::{Deserialize, Serialize};

/// Stable machine-readable error codes (snake_case on the wire).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    BadRequest,
    Unauthorized,
    Forbidden,
    NotFound,
    MethodNotAllowed,
    Conflict,
    ValidationFailed,
    InvalidCredentials,
    InvalidCsrf,
    SetupRequired,
    SetupCompleted,
    AccountDisabled,
    RateLimited,
    PayloadTooLarge,
    InvalidRange,
    UnsupportedMedia,
    UpstreamError,
    ServiceUnavailable,
    Internal,
}

impl ErrorCode {
    /// HTTP status code that accompanies this error code.
    #[must_use]
    pub fn status(self) -> u16 {
        match self {
            Self::BadRequest | Self::InvalidRange => 400,
            Self::Unauthorized | Self::InvalidCredentials | Self::InvalidCsrf => 401,
            Self::Forbidden | Self::AccountDisabled => 403,
            Self::NotFound => 404,
            Self::MethodNotAllowed => 405,
            Self::Conflict | Self::SetupCompleted => 409,
            Self::ValidationFailed | Self::UnsupportedMedia => 422,
            Self::RateLimited => 429,
            Self::PayloadTooLarge => 413,
            Self::SetupRequired => 428,
            Self::UpstreamError => 502,
            Self::ServiceUnavailable => 503,
            Self::Internal => 500,
        }
    }

    /// Stable snake_case string used on the wire and in client/SDK code.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BadRequest => "bad_request",
            Self::Unauthorized => "unauthorized",
            Self::Forbidden => "forbidden",
            Self::NotFound => "not_found",
            Self::MethodNotAllowed => "method_not_allowed",
            Self::Conflict => "conflict",
            Self::ValidationFailed => "validation_failed",
            Self::InvalidCredentials => "invalid_credentials",
            Self::InvalidCsrf => "invalid_csrf",
            Self::SetupRequired => "setup_required",
            Self::SetupCompleted => "setup_completed",
            Self::AccountDisabled => "account_disabled",
            Self::RateLimited => "rate_limited",
            Self::PayloadTooLarge => "payload_too_large",
            Self::InvalidRange => "invalid_range",
            Self::UnsupportedMedia => "unsupported_media",
            Self::UpstreamError => "upstream_error",
            Self::ServiceUnavailable => "service_unavailable",
            Self::Internal => "internal",
        }
    }
}

/// Inner error payload. `details` is structured context (field errors, retry
/// hints, etc.) and never carries secrets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApiErrorBody {
    pub code: ErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
}

/// Top-level error envelope returned by every JSON API route.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApiErrorEnvelope {
    pub error: ApiErrorBody,
}

impl ApiErrorEnvelope {
    /// Build an envelope with no details.
    #[must_use]
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            error: ApiErrorBody {
                code,
                message: message.into(),
                details: None,
            },
        }
    }

    /// Attach structured details.
    #[must_use]
    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.error.details = Some(details);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_envelope_round_trips() {
        let env = ApiErrorEnvelope::new(ErrorCode::Forbidden, "admin required")
            .with_details(serde_json::json!({ "missing_scope": "admin" }));
        let text = serde_json::to_string(&env);
        assert!(text.is_ok(), "serialize error envelope");
        let parsed: Result<ApiErrorEnvelope, _> = serde_json::from_str(
            r#"{"error":{"code":"forbidden","message":"admin required","details":{"missing_scope":"admin"}}}"#,
        );
        assert_eq!(parsed.ok(), Some(env));
    }

    #[test]
    fn error_codes_map_to_expected_statuses() {
        assert_eq!(ErrorCode::Unauthorized.status(), 401);
        assert_eq!(ErrorCode::NotFound.status(), 404);
        assert_eq!(ErrorCode::SetupCompleted.status(), 409);
        assert_eq!(ErrorCode::Internal.status(), 500);
        assert_eq!(ErrorCode::InvalidCsrf.as_str(), "invalid_csrf");
    }
}
