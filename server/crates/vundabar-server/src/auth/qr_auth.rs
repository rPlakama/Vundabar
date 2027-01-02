//! QR Code Quick Connect pairing store and HTTP handlers.
//!
//! Unauthenticated devices call `POST /api/v1/auth/qr/start` to obtain a
//! short-lived `pair_id`, human-readable 6-char `user_code`, and private
//! `poll_secret`. An authenticated user looks up and approves the request,
//! optionally attaching Main/Secondary origin URLs for native clients. The
//! initiating device redeems the pairing exactly once via `POST /api/v1/auth/qr/redeem`.

use std::collections::{HashMap, VecDeque};
use std::net::{Ipv6Addr, SocketAddr};
use std::sync::Arc;

use axum::extract::{ConnectInfo, Extension, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use parking_lot::Mutex;
use serde::Deserialize;
use vundabar_types::{
    AccountDto, AccountRole, ApiKeyScope, ErrorCode, OkResponse, QrApproveRequest, QrClientKind,
    QrLookupResponse, QrPairingStatus, QrRedeemRequest, QrRedeemResponse, QrStartRequest,
    QrStartResponse,
};

use crate::activity::log_activity;
use crate::auth::accounts::{account_by_id, hash_token};
use crate::auth::api_keys;
use crate::auth::extractors::{AuthUser, user_agent};
use crate::auth::handlers::{attach_cookies, require_browser_session, session_cookies};
use crate::auth::password::random_token;
use crate::auth::session::create_session;
use crate::db::now_ms;
use crate::error::{AppError, AppResult};
use crate::http::extract::{ApiJson, ApiQuery};
use crate::state::AppState;

/// Pairing lifetime in seconds (5 minutes).
pub const QR_TTL_SECS: u64 = 300;
const QR_TTL_MS: i64 = 300_000;
const MAX_ACTIVE_PAIRINGS: usize = 512;
const START_RATE_WINDOW_MS: i64 = 60_000;
const START_RATE_MAX_PER_KEY: usize = 30;
const MAX_RATE_BUCKETS: usize = 1024;
const DEFAULT_DEVICE_LABEL: &str = "New device";
const MAX_DEVICE_LABEL_CHARS: usize = 64;
const MAX_API_KEY_NAME_CHARS: usize = 64;
/// 32 unambiguous symbols (no `0`, `O`, `1`, `I`) so `byte & 0x1f` has zero bias.
const USER_CODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const USER_CODE_LEN: usize = 6;

/// Query parameters for `GET /api/v1/auth/qr/lookup`.
#[derive(Debug, Deserialize)]
pub struct QrLookupQuery {
    pub code: String,
    #[serde(default)]
    pub pair_id: Option<String>,
}

struct ApprovedPairing {
    account: AccountDto,
    scopes: Vec<ApiKeyScope>,
    main_url: Option<String>,
    secondary_url: Option<String>,
    url_preference: Option<String>,
}

enum PairingState {
    Pending,
    Approved(ApprovedPairing),
}

struct PairingEntry {
    pair_id: String,
    user_code: String,
    poll_secret_hash: String,
    client_kind: QrClientKind,
    device_label: String,
    expires_at: i64,
    state: PairingState,
}

impl PairingEntry {
    fn status(&self) -> QrPairingStatus {
        match &self.state {
            PairingState::Pending => QrPairingStatus::Pending,
            PairingState::Approved(_) => QrPairingStatus::Approved,
        }
    }

    fn to_lookup(&self) -> QrLookupResponse {
        QrLookupResponse {
            pair_id: self.pair_id.clone(),
            user_code: self.user_code.clone(),
            device_label: self.device_label.clone(),
            client_kind: self.client_kind,
            status: self.status(),
            expires_at: self.expires_at,
        }
    }
}

struct QrStoreInner {
    entries: HashMap<String, PairingEntry>,
    code_index: HashMap<String, String>,
    rate_buckets: HashMap<String, VecDeque<i64>>,
}

impl QrStoreInner {
    fn purge_expired(&mut self, now: i64) {
        let expired: Vec<(String, String)> = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.expires_at <= now)
            .map(|(pair_id, entry)| (pair_id.clone(), entry.user_code.clone()))
            .collect();
        for (pair_id, code) in expired {
            self.entries.remove(&pair_id);
            if self.code_index.get(&code).map(String::as_str) == Some(pair_id.as_str()) {
                self.code_index.remove(&code);
            }
        }
        let cutoff = now - START_RATE_WINDOW_MS;
        self.rate_buckets.retain(|_, hits| {
            while let Some(&oldest) = hits.front() {
                if oldest <= cutoff {
                    hits.pop_front();
                } else {
                    break;
                }
            }
            !hits.is_empty()
        });
    }

    fn check_start_rate(&mut self, source_key: &str, now: i64) -> AppResult<()> {
        if !self.rate_buckets.contains_key(source_key)
            && self.rate_buckets.len() >= MAX_RATE_BUCKETS
        {
            return Err(AppError::new(
                ErrorCode::RateLimited,
                "too many pairing requests, please try again later",
            ));
        }
        let hits = self.rate_buckets.entry(source_key.to_owned()).or_default();
        if hits.len() >= START_RATE_MAX_PER_KEY {
            return Err(AppError::new(
                ErrorCode::RateLimited,
                "too many pairing requests, please try again later",
            ));
        }
        hits.push_back(now);
        Ok(())
    }

    fn resolve_pair_id(&self, code: &str, expected_pair_id: Option<&str>) -> AppResult<String> {
        let normalized = normalize_user_code(code);
        if normalized.is_empty() {
            return Err(AppError::not_found("pairing code not found or expired"));
        }
        let Some(pair_id) = self.code_index.get(&normalized) else {
            return Err(AppError::not_found("pairing code not found or expired"));
        };
        if let Some(expected) = expected_pair_id
            && !expected.is_empty()
            && expected != pair_id
        {
            return Err(AppError::not_found("pairing code not found or expired"));
        }
        Ok(pair_id.clone())
    }

    fn remove_entry(&mut self, pair_id: &str) -> Option<PairingEntry> {
        let entry = self.entries.remove(pair_id)?;
        if self.code_index.get(&entry.user_code).map(String::as_str) == Some(pair_id) {
            self.code_index.remove(&entry.user_code);
        }
        Some(entry)
    }
}

enum RedeemOutcome {
    Expired,
    Unauthorized,
    Pending,
    Approved {
        client_kind: QrClientKind,
        device_label: String,
        approved: ApprovedPairing,
    },
}

/// Thread-safe in-memory store for short-lived QR pairing sessions.
pub struct QrPairingStore {
    inner: Mutex<QrStoreInner>,
}

impl Default for QrPairingStore {
    fn default() -> Self {
        Self::new()
    }
}

impl QrPairingStore {
    /// Create an empty pairing store.
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(QrStoreInner {
                entries: HashMap::new(),
                code_index: HashMap::new(),
                rate_buckets: HashMap::new(),
            }),
        }
    }

    fn start(
        &self,
        source_key: &str,
        client_kind: QrClientKind,
        device_label: String,
    ) -> AppResult<QrStartResponse> {
        let now = now_ms();
        let expires_at = now + QR_TTL_MS;

        let mut inner = self.inner.lock();
        inner.purge_expired(now);
        inner.check_start_rate(source_key, now)?;
        if inner.entries.len() >= MAX_ACTIVE_PAIRINGS {
            return Err(AppError::new(
                ErrorCode::RateLimited,
                "too many active pairing sessions, please try again shortly",
            ));
        }
        let pair_id = uuid::Uuid::now_v7().to_string();
        let poll_secret = random_token(32)?;
        let poll_secret_hash = hash_token(&poll_secret);
        let user_code = generate_unique_code(&inner.code_index)?;
        inner.code_index.insert(user_code.clone(), pair_id.clone());
        inner.entries.insert(
            pair_id.clone(),
            PairingEntry {
                pair_id: pair_id.clone(),
                user_code: user_code.clone(),
                poll_secret_hash,
                client_kind,
                device_label,
                expires_at,
                state: PairingState::Pending,
            },
        );
        Ok(QrStartResponse {
            pair_id,
            user_code,
            poll_secret,
            expires_at,
            ttl_secs: QR_TTL_SECS,
        })
    }

    fn lookup(&self, code: &str, expected_pair_id: Option<&str>) -> AppResult<QrLookupResponse> {
        let now = now_ms();
        let mut inner = self.inner.lock();
        inner.purge_expired(now);
        let pair_id = inner.resolve_pair_id(code, expected_pair_id)?;
        let Some(entry) = inner.entries.get(&pair_id) else {
            return Err(AppError::not_found("pairing code not found or expired"));
        };
        Ok(entry.to_lookup())
    }

    fn approve(
        &self,
        code: &str,
        expected_pair_id: Option<&str>,
        approved: ApprovedPairing,
    ) -> AppResult<String> {
        let now = now_ms();
        let mut inner = self.inner.lock();
        inner.purge_expired(now);
        let pair_id = inner.resolve_pair_id(code, expected_pair_id)?;
        let Some(entry) = inner.entries.get_mut(&pair_id) else {
            return Err(AppError::not_found("pairing code not found or expired"));
        };
        if !matches!(entry.state, PairingState::Pending) {
            return Err(AppError::conflict(
                "pairing request has already been processed",
            ));
        }
        if entry.client_kind == QrClientKind::Web
            && approved.account.role == AccountRole::Admin
            && !approved.scopes.contains(&ApiKeyScope::Admin)
        {
            return Err(AppError::validation(
                "web sessions automatically grant full admin access for admin accounts; enable 'Include admin access' or sign in with a native client",
            ));
        }
        let label = entry.device_label.clone();
        entry.state = PairingState::Approved(approved);
        Ok(label)
    }

    fn redeem(&self, pair_id: &str, secret_hash: &str) -> RedeemOutcome {
        let now = now_ms();
        let mut inner = self.inner.lock();
        inner.purge_expired(now);
        let Some(entry) = inner.entries.get(pair_id) else {
            return RedeemOutcome::Expired;
        };
        if !constant_time_eq(entry.poll_secret_hash.as_bytes(), secret_hash.as_bytes()) {
            return RedeemOutcome::Unauthorized;
        }
        if matches!(entry.state, PairingState::Pending) {
            return RedeemOutcome::Pending;
        }
        let Some(removed) = inner.remove_entry(pair_id) else {
            return RedeemOutcome::Expired;
        };
        match removed.state {
            PairingState::Approved(approved) => RedeemOutcome::Approved {
                client_kind: removed.client_kind,
                device_label: removed.device_label,
                approved,
            },
            PairingState::Pending => RedeemOutcome::Pending,
        }
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn normalize_user_code(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

fn generate_unique_code(existing: &HashMap<String, String>) -> AppResult<String> {
    let mut buf = [0u8; USER_CODE_LEN];
    for _ in 0..16 {
        getrandom::fill(&mut buf).map_err(|_| AppError::internal("random source unavailable"))?;
        let code: String = buf
            .iter()
            .map(|b| char::from(USER_CODE_ALPHABET[usize::from(b & 0x1f)]))
            .collect();
        if !existing.contains_key(&code) {
            return Ok(code);
        }
    }
    Err(AppError::internal("unable to allocate unique pairing code"))
}

fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

fn sanitize_device_label(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_control() && !is_bidi_control(*c))
        .take(MAX_DEVICE_LABEL_CHARS)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        DEFAULT_DEVICE_LABEL.to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn source_key_from_connect_info(connect_info: Option<&ConnectInfo<SocketAddr>>) -> String {
    match connect_info {
        Some(ConnectInfo(addr)) => addr.ip().to_string(),
        None => "direct".to_owned(),
    }
}

fn validate_port(port: &str) -> bool {
    !port.is_empty()
        && port.bytes().all(|b| b.is_ascii_digit())
        && matches!(port.parse::<u16>(), Ok(1..=65535))
}

fn validate_origin_url(field: &str, raw: Option<&str>) -> AppResult<Option<String>> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(AppError::validation(format!(
            "{field} must not contain whitespace or control characters"
        )));
    }
    if trimmed.contains('@')
        || trimmed.contains('?')
        || trimmed.contains('#')
        || trimmed.contains('\\')
    {
        return Err(AppError::validation(format!(
            "{field} must be an http(s) origin without userinfo, query, fragment, or backslashes"
        )));
    }
    let Some((scheme_raw, after_scheme)) = trimmed.split_once("://") else {
        return Err(AppError::validation(format!(
            "{field} must start with http:// or https://"
        )));
    };
    let scheme = scheme_raw.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(AppError::validation(format!(
            "{field} must use the http or https scheme"
        )));
    }
    let (authority, raw_path) = match after_scheme.split_once('/') {
        Some((auth, rest)) => (auth, Some(rest)),
        None => (after_scheme, None),
    };
    if authority.is_empty() {
        return Err(AppError::validation(format!(
            "{field} must contain a valid host and optional port"
        )));
    }
    let valid_authority = if let Some(rest) = authority.strip_prefix('[') {
        match rest.split_once(']') {
            Some((addr, "")) => addr.parse::<Ipv6Addr>().is_ok(),
            Some((addr, port_part)) => {
                addr.parse::<Ipv6Addr>().is_ok()
                    && port_part.strip_prefix(':').is_some_and(validate_port)
            }
            None => false,
        }
    } else {
        let (host, port_ok) = match authority.split_once(':') {
            Some((host, port)) => (host, !port.contains(':') && validate_port(port)),
            None => (authority, true),
        };
        port_ok
            && !host.is_empty()
            && !host.starts_with('.')
            && !host.starts_with('-')
            && !host.ends_with('-')
            && !host.contains("..")
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    };
    if !valid_authority {
        return Err(AppError::validation(format!(
            "{field} must contain a valid host and optional port"
        )));
    }
    let normalized_path = match raw_path {
        None | Some("") => String::new(),
        Some(rest) => {
            if rest.contains("//") {
                return Err(AppError::validation(format!(
                    "{field} must not contain empty '//' path segments"
                )));
            }
            let path = rest.strip_suffix('/').unwrap_or(rest);
            if path.is_empty() {
                String::new()
            } else {
                for seg in path.split('/') {
                    let lower = seg.to_ascii_lowercase();
                    if seg.is_empty()
                        || seg == "."
                        || seg == ".."
                        || lower.contains("%2e")
                        || lower.contains("%2f")
                        || lower.contains("%5c")
                    {
                        return Err(AppError::validation(format!(
                            "{field} contains an invalid path segment"
                        )));
                    }
                }
                format!("/{path}")
            }
        }
    };
    Ok(Some(format!("{scheme}://{authority}{normalized_path}")))
}

fn validate_url_preference(raw: Option<&str>) -> AppResult<Option<String>> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    match trimmed {
        "prefer_main" | "prefer_secondary" => Ok(Some(trimmed.to_owned())),
        _ => Err(AppError::validation(
            "url_preference must be 'prefer_main' or 'prefer_secondary'",
        )),
    }
}

fn empty_redeem_response(status: QrPairingStatus) -> QrRedeemResponse {
    QrRedeemResponse {
        status,
        account: None,
        api_key: None,
        scopes: Vec::new(),
        csrf_token: None,
        main_url: None,
        secondary_url: None,
        url_preference: None,
        server_instance_id: None,
    }
}

/// `POST /api/v1/auth/qr/start` — public endpoint to begin QR pairing.
pub async fn start_qr(
    State(state): State<Arc<AppState>>,
    connect_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    ApiJson(req): ApiJson<QrStartRequest>,
) -> AppResult<Json<QrStartResponse>> {
    let source_key = source_key_from_connect_info(connect_info.as_ref().map(|Extension(ci)| ci));
    let device_label = sanitize_device_label(&req.device_label);
    let response = state
        .qr_pairings
        .start(&source_key, req.client_kind, device_label)?;
    Ok(Json(response))
}

/// `GET /api/v1/auth/qr/lookup?code=...&pair_id=...` — inspect a pending pairing.
pub async fn lookup_qr(
    State(state): State<Arc<AppState>>,
    _auth: AuthUser,
    ApiQuery(query): ApiQuery<QrLookupQuery>,
) -> AppResult<Json<QrLookupResponse>> {
    let pair_id = query.pair_id.as_deref().map(str::trim);
    let found = state.qr_pairings.lookup(&query.code, pair_id)?;
    Ok(Json(found))
}

/// `POST /api/v1/auth/qr/approve` — approve a pending QR pairing request.
pub async fn approve_qr(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    ApiJson(req): ApiJson<QrApproveRequest>,
) -> AppResult<Json<OkResponse>> {
    require_browser_session(&auth)?;
    auth.require_csrf(&headers)?;
    if req.include_admin && !auth.is_admin() {
        return Err(AppError::forbidden(
            "admin role and scope required to grant admin access",
        ));
    }
    let main_url = validate_origin_url("main_url", req.main_url.as_deref())?;
    let secondary_url = validate_origin_url("secondary_url", req.secondary_url.as_deref())?;
    let url_preference = validate_url_preference(req.url_preference.as_deref())?;

    let mut scopes = vec![
        ApiKeyScope::ReadWatch,
        ApiKeyScope::ReadRead,
        ApiKeyScope::ReadListen,
        ApiKeyScope::WriteProgress,
    ];
    if req.include_admin && auth.is_admin() {
        scopes.push(ApiKeyScope::Admin);
    }

    let approved = ApprovedPairing {
        account: auth.account.clone(),
        scopes,
        main_url,
        secondary_url,
        url_preference,
    };
    let pair_id = req.pair_id.as_deref().map(str::trim);
    let device_label = state
        .qr_pairings
        .approve(&req.user_code, pair_id, approved)?;
    log_activity(
        &state.db,
        "auth.qr_approved",
        "info",
        &format!(
            "QR login approved for '{}' ({device_label})",
            auth.account.username
        ),
        Some(auth.account.id),
        None,
    )
    .await?;
    Ok(Json(OkResponse::ok()))
}

/// `POST /api/v1/auth/qr/redeem` — poll and atomically consume an approved pairing.
pub async fn redeem_qr(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiJson(req): ApiJson<QrRedeemRequest>,
) -> AppResult<Response> {
    let secret_hash = hash_token(&req.poll_secret);
    let outcome = state.qr_pairings.redeem(req.pair_id.trim(), &secret_hash);
    let (client_kind, device_label, approved) = match outcome {
        RedeemOutcome::Expired => {
            return Ok(Json(empty_redeem_response(QrPairingStatus::Expired)).into_response());
        }
        RedeemOutcome::Unauthorized => {
            return Err(AppError::unauthorized("invalid pairing secret"));
        }
        RedeemOutcome::Pending => {
            return Ok(Json(empty_redeem_response(QrPairingStatus::Pending)).into_response());
        }
        RedeemOutcome::Approved {
            client_kind,
            device_label,
            approved,
        } => (client_kind, device_label, approved),
    };

    let Some(account_row) = account_by_id(&state.db, approved.account.id).await? else {
        return Ok(Json(empty_redeem_response(QrPairingStatus::Expired)).into_response());
    };
    if account_row.dto.disabled {
        return Err(AppError::new(
            ErrorCode::AccountDisabled,
            "this account is disabled",
        ));
    }
    let account = account_row.dto;
    let mut scopes = approved.scopes;
    if account.role != AccountRole::Admin {
        scopes.retain(|s| *s != ApiKeyScope::Admin);
    }
    let scope_names: Vec<String> = scopes.iter().map(|s| s.as_str().to_owned()).collect();

    match client_kind {
        QrClientKind::Native => {
            let key_name: String = format!("QR Login — {device_label}")
                .chars()
                .take(MAX_API_KEY_NAME_CHARS)
                .collect();
            let created =
                api_keys::create_api_key(&state.db, account.id, &key_name, &scopes, false, false)
                    .await?;
            log_activity(
                &state.db,
                "auth.qr_redeemed",
                "info",
                &format!(
                    "QR login redeemed for '{}' ({device_label}, key {})",
                    account.username, created.key.prefix
                ),
                Some(account.id),
                None,
            )
            .await?;
            Ok(Json(QrRedeemResponse {
                status: QrPairingStatus::Approved,
                account: Some(account),
                api_key: Some(created.token),
                scopes: scope_names,
                csrf_token: None,
                main_url: approved.main_url,
                secondary_url: approved.secondary_url,
                url_preference: approved.url_preference,
                server_instance_id: Some(state.instance_id.clone()),
            })
            .into_response())
        }
        QrClientKind::Web => {
            let ua = user_agent(&headers);
            let session = create_session(&state.db, account.id, ua.as_deref()).await?;
            log_activity(
                &state.db,
                "auth.qr_redeemed",
                "info",
                &format!(
                    "QR web session redeemed for '{}' ({device_label})",
                    account.username
                ),
                Some(account.id),
                None,
            )
            .await?;
            let body = QrRedeemResponse {
                status: QrPairingStatus::Approved,
                account: Some(account),
                api_key: None,
                scopes: scope_names,
                csrf_token: Some(session.csrf_token.clone()),
                main_url: None,
                secondary_url: None,
                url_preference: None,
                server_instance_id: Some(state.instance_id.clone()),
            };
            let mut response = Json(body).into_response();
            attach_cookies(
                &mut response,
                &session_cookies(&state, &session.token, &session.csrf_token),
            );
            Ok(response)
        }
    }
}

/// QR Quick Connect routes (merged into `auth::router()`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/auth/qr/start", post(start_qr))
        .route("/api/v1/auth/qr/lookup", get(lookup_qr))
        .route("/api/v1/auth/qr/approve", post(approve_qr))
        .route("/api/v1/auth/qr/redeem", post(redeem_qr))
}

#[cfg(test)]
#[path = "qr_auth_tests.rs"]
mod tests;
