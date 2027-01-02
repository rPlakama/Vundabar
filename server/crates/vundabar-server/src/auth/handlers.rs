//! Auth HTTP handlers: first-run setup, login/logout, session listing,
//! password change, sign-out-all and scoped API-key management.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use vundabar_types::{
    AccountRole, AuthMeResponse, AuthStatusResponse, ChangePasswordRequest, CreateApiKeyRequest,
    CreatedApiKeyResponse, ErrorCode, LoginRequest, OkResponse, SetupRequest, SignOutAllResponse,
};

use crate::activity::log_activity;
use crate::auth::accounts::{account_by_username, account_count, insert_account, update_password};
use crate::auth::acl::Credential;
use crate::auth::extractors::{AuthUser, OptionalAuth, user_agent};
use crate::auth::password::{hash_password, validate_password, validate_username, verify_password};
use crate::auth::session::{
    create_session, delete_own_session, delete_sessions_for_account, list_sessions, resolve_session,
};
use crate::auth::tokens::{SESSION_TTL_SECS, clear_cookies, csrf_cookie, session_cookie};
use crate::auth::{api_keys, secret::SecretString};
use crate::error::{AppError, AppResult};
use crate::state::AppState;

pub(crate) fn attach_cookies(response: &mut Response, cookies: &[String]) {
    for cookie in cookies {
        if let Ok(value) = header::HeaderValue::from_str(cookie) {
            response.headers_mut().append(header::SET_COOKIE, value);
        }
    }
}

pub(crate) fn session_cookies(state: &AppState, token: &str, csrf: &str) -> Vec<String> {
    let secure = state.config.secure_cookies;
    vec![
        session_cookie(token, secure, SESSION_TTL_SECS),
        csrf_cookie(csrf, secure, SESSION_TTL_SECS),
    ]
}

/// GET /api/v1/auth/status — public bootstrap state.
pub async fn status(
    State(state): State<Arc<AppState>>,
    OptionalAuth(auth): OptionalAuth,
) -> AppResult<Json<AuthStatusResponse>> {
    let needs_setup = account_count(&state.db).await? == 0;
    Ok(Json(match auth {
        Some(ctx) if !needs_setup => AuthStatusResponse {
            needs_setup,
            authenticated: true,
            account: Some(ctx.account.clone()),
            csrf_token: ctx.csrf_token().map(str::to_owned),
            scopes: ctx.scope_names(),
        },
        _ => AuthStatusResponse {
            needs_setup,
            authenticated: false,
            account: None,
            csrf_token: None,
            scopes: Vec::new(),
        },
    }))
}

/// POST /api/v1/auth/setup — creates the first admin (locked once any account exists).
pub async fn setup(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    crate::http::extract::ApiJson(req): crate::http::extract::ApiJson<SetupRequest>,
) -> AppResult<Response> {
    if account_count(&state.db).await? > 0 {
        return Err(AppError::new(
            ErrorCode::SetupCompleted,
            "initial setup has already been completed",
        ));
    }
    let username = validate_username(&req.username)?;
    validate_password(&req.password)?;
    let password = SecretString::new(req.password);
    let hash = tokio::task::spawn_blocking(move || hash_password(password.expose()))
        .await
        .map_err(|_| AppError::internal("password hashing task failed"))??;
    let account = insert_account(&state.db, &username, &hash, AccountRole::Admin).await?;
    let ua = user_agent(&headers);
    let session = create_session(&state.db, account.id, ua.as_deref()).await?;
    log_activity(
        &state.db,
        "auth.setup",
        "info",
        &format!("initial admin '{username}' created"),
        Some(account.id),
        None,
    )
    .await?;
    let body = AuthMeResponse {
        account,
        csrf_token: session.csrf_token.clone(),
        scopes: vec!["*".to_owned()],
    };
    let mut response = Json(body).into_response();
    attach_cookies(
        &mut response,
        &session_cookies(&state, &session.token, &session.csrf_token),
    );
    Ok(response)
}

/// POST /api/v1/auth/login — cookie session + CSRF token.
pub async fn login(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    crate::http::extract::ApiJson(req): crate::http::extract::ApiJson<LoginRequest>,
) -> AppResult<Response> {
    let username = req.username.trim().to_owned();
    let password = SecretString::new(req.password);
    let row = account_by_username(&state.db, &username).await?;
    // Hash-in-a-blocking-thread even when the user is missing so the timing
    // profile does not trivially reveal account existence.
    let stored_hash = row.as_ref().map(|r| r.password_hash.clone());
    let verify_password_owned = SecretString::new(password.into_inner());
    let verified = tokio::task::spawn_blocking(move || match stored_hash {
        Some(hash) => verify_password(verify_password_owned.expose(), &hash),
        None => {
            let _ = hash_password("timing-equalizer-password");
            false
        }
    })
    .await
    .map_err(|_| AppError::internal("password verification task failed"))?;
    let Some(row) = row else {
        log_activity(
            &state.db,
            "auth.login_failed",
            "warn",
            "login attempt for unknown account",
            None,
            None,
        )
        .await?;
        return Err(AppError::new(
            ErrorCode::InvalidCredentials,
            "invalid username or password",
        ));
    };
    if !verified {
        log_activity(
            &state.db,
            "auth.login_failed",
            "warn",
            &format!("invalid password for '{}'", row.dto.username),
            Some(row.dto.id),
            None,
        )
        .await?;
        return Err(AppError::new(
            ErrorCode::InvalidCredentials,
            "invalid username or password",
        ));
    }
    if row.dto.disabled {
        return Err(AppError::new(
            ErrorCode::AccountDisabled,
            "this account is disabled",
        ));
    }
    let ua = user_agent(&headers);
    let session = create_session(&state.db, row.dto.id, ua.as_deref()).await?;
    log_activity(
        &state.db,
        "auth.login",
        "info",
        &format!("'{}' signed in", row.dto.username),
        Some(row.dto.id),
        None,
    )
    .await?;
    let scopes = match row.dto.role {
        AccountRole::Admin => vec!["*".to_owned()],
        AccountRole::Member => vec![
            "read:watch".to_owned(),
            "read:read".to_owned(),
            "read:listen".to_owned(),
            "write:progress".to_owned(),
        ],
    };
    let body = AuthMeResponse {
        account: row.dto,
        csrf_token: session.csrf_token.clone(),
        scopes,
    };
    let mut response = Json(body).into_response();
    attach_cookies(
        &mut response,
        &session_cookies(&state, &session.token, &session.csrf_token),
    );
    Ok(response)
}

/// POST /api/v1/auth/logout — revoke the current session and clear cookies.
pub async fn logout(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
) -> AppResult<Response> {
    auth.require_csrf(&headers)?;
    if let Credential::Session { session_id, .. } = &auth.credential {
        crate::auth::session::delete_session(&state.db, *session_id).await?;
    }
    log_activity(
        &state.db,
        "auth.logout",
        "info",
        &format!("'{}' signed out", auth.account.username),
        Some(auth.account.id),
        None,
    )
    .await?;
    let mut response = Json(OkResponse::ok()).into_response();
    attach_cookies(&mut response, &clear_cookies(state.config.secure_cookies));
    Ok(response)
}

/// GET /api/v1/auth/me — current identity + CSRF token.
pub async fn me(auth: AuthUser) -> AppResult<Json<AuthMeResponse>> {
    Ok(Json(AuthMeResponse {
        account: auth.account.clone(),
        csrf_token: auth.csrf_token().unwrap_or_default().to_owned(),
        scopes: auth.scope_names(),
    }))
}

/// POST /api/v1/auth/password — change own password (revokes other sessions).
pub async fn change_password(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    crate::http::extract::ApiJson(req): crate::http::extract::ApiJson<ChangePasswordRequest>,
) -> AppResult<Json<OkResponse>> {
    auth.require_csrf(&headers)?;
    let current = SecretString::new(req.current_password);
    let new = SecretString::new(req.new_password);
    let row = crate::auth::accounts::account_by_id(&state.db, auth.account.id)
        .await?
        .ok_or_else(|| AppError::unauthorized("account no longer exists"))?;
    let current_clone = SecretString::new(current.expose().to_owned());
    let hash = row.password_hash.clone();
    let verified =
        tokio::task::spawn_blocking(move || verify_password(current_clone.expose(), &hash))
            .await
            .map_err(|_| AppError::internal("password verification task failed"))?;
    if !verified {
        return Err(AppError::new(
            ErrorCode::InvalidCredentials,
            "current password is incorrect",
        ));
    }
    validate_password(new.expose())?;
    let new_for_hash = SecretString::new(new.expose().to_owned());
    let new_hash = tokio::task::spawn_blocking(move || hash_password(new_for_hash.expose()))
        .await
        .map_err(|_| AppError::internal("password hashing task failed"))??;
    update_password(&state.db, auth.account.id, &new_hash).await?;
    delete_sessions_for_account(&state.db, auth.account.id, auth.session_id()).await?;
    log_activity(
        &state.db,
        "auth.password_changed",
        "info",
        "password changed",
        Some(auth.account.id),
        None,
    )
    .await?;
    Ok(Json(OkResponse::ok()))
}

/// POST /api/v1/auth/sign-out-all — revoke every session of the account.
pub async fn sign_out_all(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
) -> AppResult<Response> {
    auth.require_csrf(&headers)?;
    let revoked = delete_sessions_for_account(&state.db, auth.account.id, None).await?;
    log_activity(
        &state.db,
        "auth.sign_out_all",
        "info",
        "all sessions revoked",
        Some(auth.account.id),
        None,
    )
    .await?;
    let mut response = Json(SignOutAllResponse { revoked }).into_response();
    attach_cookies(&mut response, &clear_cookies(state.config.secure_cookies));
    Ok(response)
}

/// GET /api/v1/auth/sessions — own active sessions/devices.
pub async fn list_own_sessions(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
) -> AppResult<Json<Vec<vundabar_types::SessionDto>>> {
    let sessions = list_sessions(&state.db, auth.account.id, auth.session_id()).await?;
    Ok(Json(sessions))
}

/// DELETE /api/v1/auth/sessions/{id} — revoke one of own sessions.
pub async fn delete_own_session_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(session_id): Path<i64>,
) -> AppResult<Response> {
    auth.require_csrf(&headers)?;
    let removed = delete_own_session(&state.db, auth.account.id, session_id).await?;
    if !removed {
        return Err(AppError::not_found("session not found"));
    }
    log_activity(
        &state.db,
        "auth.session_revoked",
        "info",
        &format!("session #{session_id} revoked"),
        Some(auth.account.id),
        None,
    )
    .await?;
    let mut response = Json(OkResponse::ok()).into_response();
    if auth.session_id() == Some(session_id) {
        attach_cookies(&mut response, &clear_cookies(state.config.secure_cookies));
    }
    Ok(response)
}

/// GET /api/v1/auth/api-keys — own API key metadata.
pub async fn list_api_keys_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
) -> AppResult<Json<Vec<vundabar_types::ApiKeyDto>>> {
    let keys = api_keys::list_api_keys(&state.db, auth.account.id).await?;
    Ok(Json(keys))
}

pub(crate) fn require_browser_session(auth: &crate::auth::acl::AuthContext) -> AppResult<()> {
    match auth.credential {
        Credential::Session { .. } => Ok(()),
        Credential::ApiKey { .. } => Err(AppError::forbidden(
            "this action requires a browser session",
        )),
    }
}

/// POST /api/v1/auth/api-keys — create a scoped key (token returned once).
pub async fn create_api_key_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    crate::http::extract::ApiJson(req): crate::http::extract::ApiJson<CreateApiKeyRequest>,
) -> AppResult<Json<CreatedApiKeyResponse>> {
    auth.require_csrf(&headers)?;
    require_browser_session(&auth)?;
    auth.require_scope(vundabar_types::ApiKeyScope::WriteProgress)?;
    let created = api_keys::create_api_key(
        &state.db,
        auth.account.id,
        &req.name,
        &req.scopes,
        req.allow_external,
        state.config.internal_rpc_allow_admin,
    )
    .await?;
    log_activity(
        &state.db,
        "auth.api_key_created",
        "info",
        &format!(
            "API key '{}' created ({}, allow_external={})",
            created.key.name, created.key.prefix, created.key.allow_external
        ),
        Some(auth.account.id),
        None,
    )
    .await?;
    Ok(Json(created))
}

/// DELETE /api/v1/auth/api-keys/{id} — revoke own key.
pub async fn delete_api_key_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(key_id): Path<i64>,
) -> AppResult<Json<OkResponse>> {
    auth.require_csrf(&headers)?;
    require_browser_session(&auth)?;
    let removed = api_keys::delete_api_key(&state.db, auth.account.id, key_id).await?;
    if !removed {
        return Err(AppError::not_found("API key not found"));
    }
    log_activity(
        &state.db,
        "auth.api_key_revoked",
        "info",
        &format!("API key #{key_id} revoked"),
        Some(auth.account.id),
        None,
    )
    .await?;
    Ok(Json(OkResponse::ok()))
}

/// Resolve a session token outside handlers (kept for admin tooling/tests).
pub async fn resolve_session_token(state: &AppState, token: &str) -> AppResult<bool> {
    Ok(resolve_session(&state.db, token).await?.is_some())
}

/// Auth routes (mounted under `/api/v1`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/auth/status", get(status))
        .route("/api/v1/auth/setup", post(setup))
        .route("/api/v1/auth/login", post(login))
        .route("/api/v1/auth/logout", post(logout))
        .route("/api/v1/auth/me", get(me))
        .route("/api/v1/auth/password", post(change_password))
        .route("/api/v1/auth/sign-out-all", post(sign_out_all))
        .route("/api/v1/auth/sessions", get(list_own_sessions))
        .route(
            "/api/v1/auth/sessions/{id}",
            delete(delete_own_session_handler),
        )
        .route(
            "/api/v1/auth/api-keys",
            get(list_api_keys_handler).post(create_api_key_handler),
        )
        .route("/api/v1/auth/api-keys/{id}", delete(delete_api_key_handler))
        .merge(crate::auth::qr_auth::router())
}
