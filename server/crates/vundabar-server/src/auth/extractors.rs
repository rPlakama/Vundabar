//! Axum extractors for authentication: `AuthUser` (any valid credential),
//! `AdminUser` (admin role + `admin` scope) and `OptionalAuth`.

use std::ops::Deref;
use std::sync::Arc;

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::{HeaderMap, header};

use crate::auth::acl::AuthContext;
use crate::auth::api_keys::resolve_api_key;
use crate::auth::session::resolve_session;
use crate::auth::tokens::{SESSION_COOKIE, bearer_token, cookie_value};
use crate::error::{AppError, AppResult};
use crate::state::AppState;

/// Resolve the request credential to an optional [`AuthContext`].
///
/// * A present but invalid `Authorization: Bearer ...` is an error (never
///   silently downgraded to cookie auth).
/// * A missing/expired session cookie is treated as anonymous.
pub async fn authenticate_optional(
    headers: &HeaderMap,
    state: &AppState,
) -> AppResult<Option<AuthContext>> {
    if headers.contains_key(header::AUTHORIZATION) {
        let token = bearer_token(headers)
            .ok_or_else(|| AppError::unauthorized("malformed Authorization header"))?;
        let resolved = resolve_api_key(&state.db, &token).await?;
        return match resolved {
            Some(key) => Ok(Some(AuthContext::from_api_key(key))),
            None => Err(AppError::unauthorized("invalid or revoked API key")),
        };
    }
    let Some(token) = cookie_value(headers, SESSION_COOKIE) else {
        return Ok(None);
    };
    if token.is_empty() {
        return Ok(None);
    }
    Ok(resolve_session(&state.db, token)
        .await?
        .map(AuthContext::from_session))
}

/// Authenticated user context; rejects with `401 unauthorized` when missing.
#[derive(Debug, Clone)]
pub struct AuthUser(pub AuthContext);

impl Deref for AuthUser {
    type Target = AuthContext;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl FromRequestParts<Arc<AppState>> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        match authenticate_optional(&parts.headers, state).await? {
            Some(ctx) => Ok(Self(ctx)),
            None => Err(AppError::unauthorized("authentication required")),
        }
    }
}

/// Optional authentication: anonymous requests yield `None`, invalid Bearer
/// keys still fail closed.
#[derive(Debug, Clone)]
pub struct OptionalAuth(pub Option<AuthContext>);

impl FromRequestParts<Arc<AppState>> for OptionalAuth {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        Ok(Self(authenticate_optional(&parts.headers, state).await?))
    }
}

/// Admin-only context: requires an admin account and the `admin` scope.
#[derive(Debug, Clone)]
pub struct AdminUser(pub AuthContext);

impl Deref for AdminUser {
    type Target = AuthContext;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl FromRequestParts<Arc<AppState>> for AdminUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        let ctx = match authenticate_optional(&parts.headers, state).await? {
            Some(ctx) => ctx,
            None => return Err(AppError::unauthorized("authentication required")),
        };
        ctx.require_admin()?;
        Ok(Self(ctx))
    }
}

/// Best-effort client user agent from request headers.
#[must_use]
pub fn user_agent(headers: &HeaderMap) -> Option<String> {
    headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.chars().take(200).collect())
}
