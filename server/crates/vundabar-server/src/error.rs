//! Application error type mapped to the typed JSON error envelope.

use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use vundabar_types::{ApiErrorEnvelope, ErrorCode};

/// Convenience alias used by every handler and service.
pub type AppResult<T> = Result<T, AppError>;

/// Error carrying a stable code, a safe user-facing message and optional
/// structured details. Internal causes are logged server-side, never leaked.
#[derive(Debug, Clone)]
pub struct AppError {
    pub code: ErrorCode,
    pub message: String,
    pub details: Option<serde_json::Value>,
}

impl AppError {
    #[must_use]
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            details: None,
        }
    }

    #[must_use]
    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(details);
        self
    }

    #[must_use]
    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::BadRequest, message)
    }

    #[must_use]
    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Unauthorized, message)
    }

    #[must_use]
    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Forbidden, message)
    }

    #[must_use]
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::NotFound, message)
    }

    #[must_use]
    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Conflict, message)
    }

    #[must_use]
    pub fn validation(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::ValidationFailed, message)
    }

    #[must_use]
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Internal, message)
    }

    /// Convert into the wire envelope.
    #[must_use]
    pub fn envelope(&self) -> ApiErrorEnvelope {
        let mut env = ApiErrorEnvelope::new(self.code, self.message.clone());
        if let Some(details) = &self.details {
            env = env.with_details(details.clone());
        }
        env
    }

    /// HTTP status for this error.
    #[must_use]
    pub fn status(&self) -> StatusCode {
        StatusCode::from_u16(self.code.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for AppError {}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = self.status();
        let body = serde_json::to_vec(&self.envelope()).unwrap_or_else(|_| {
            b"{\"error\":{\"code\":\"internal\",\"message\":\"serialization failure\"}}".to_vec()
        });
        let mut response = Response::new(axum::body::Body::from(body));
        *response.status_mut() = status;
        if let Ok(value) = header::HeaderValue::from_str("application/json; charset=utf-8") {
            response.headers_mut().insert(header::CONTENT_TYPE, value);
        }
        response
    }
}

impl From<sqlx::Error> for AppError {
    fn from(err: sqlx::Error) -> Self {
        match err {
            sqlx::Error::RowNotFound => Self::new(ErrorCode::NotFound, "resource not found"),
            sqlx::Error::Database(db_err) => {
                let code = db_err.code().unwrap_or_default();
                let msg = db_err.message().to_owned();
                if code == "2067" || code == "1555" || msg.contains("UNIQUE constraint failed") {
                    return Self::new(ErrorCode::Conflict, "resource already exists");
                }
                if msg.contains("FOREIGN KEY constraint failed") {
                    return Self::new(
                        ErrorCode::ValidationFailed,
                        "referenced resource does not exist",
                    );
                }
                tracing::error!(error = %msg, "database error");
                Self::internal("database error")
            }
            other => {
                tracing::error!(error = %other, "sqlite error");
                Self::internal("database error")
            }
        }
    }
}

impl From<crate::db::DbError> for AppError {
    fn from(err: crate::db::DbError) -> Self {
        tracing::error!(error = %err, "database layer error");
        Self::internal("database unavailable")
    }
}

impl From<std::io::Error> for AppError {
    fn from(err: std::io::Error) -> Self {
        match err.kind() {
            std::io::ErrorKind::NotFound => Self::not_found("resource not found"),
            std::io::ErrorKind::PermissionDenied => Self::forbidden("permission denied"),
            _ => {
                tracing::error!(error = %err, "io error");
                Self::internal("storage error")
            }
        }
    }
}

impl From<serde_json::Error> for AppError {
    fn from(err: serde_json::Error) -> Self {
        tracing::error!(error = %err, "json error");
        Self::internal("serialization error")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses_and_envelope_shape() {
        let err = AppError::forbidden("admin required")
            .with_details(serde_json::json!({"role":"member"}));
        assert_eq!(err.status(), StatusCode::FORBIDDEN);
        let env = err.envelope();
        assert_eq!(env.error.code, ErrorCode::Forbidden);
        assert_eq!(env.error.message, "admin required");
        assert!(env.error.details.is_some());
    }

    #[test]
    fn sqlx_row_not_found_maps_to_404() {
        let err = AppError::from(sqlx::Error::RowNotFound);
        assert_eq!(err.code, ErrorCode::NotFound);
        assert_eq!(err.status(), StatusCode::NOT_FOUND);
    }
}
