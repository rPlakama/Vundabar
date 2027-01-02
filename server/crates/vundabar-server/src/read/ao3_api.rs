//! AO3 integration routes: encrypted session handoff/status/logout, remote
//! search with cached fallback, work detail and import into the local Read
//! catalog.
//!
//! * Cookies are posted once through `POST .../session/handoff`, serialized to
//!   JSON, encrypted with AES-256-GCM (`vundabar_ao3::session_crypto`, key in
//!   `<data_dir>/ao3.key` mode 0600) and stored in `ao3_sessions`. Plaintext
//!   cookie values are wrapped in `SecretString` (zeroized, redacted) and are
//!   never logged or returned by any route.
//! * `GET .../ao3/search` uses the active AO3 client (strict SSRF policy by
//!   default; operator allowlist of only `settings.ao3.base_url` when
//!   `security.allow_private_provider_endpoints` is enabled). If AO3 is
//!   unreachable the endpoint falls back to cached `read_works` rows with
//!   `source: "cache"` + `warning`.
//! * `POST .../ao3/works/{ao3_id}/import` fetches the work + every published
//!   chapter, sanitizes chapter HTML and persists `read_works`, `read_chapters`
//!   and `media.db:chapter_cache` so the shared novel reader can serve it.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use vundabar_ao3::{
    Ao3Client, Ao3ClientConfig, Ao3Error, Ao3Query, HandoffError, HandoffMode, SecretString,
    SessionKey, SessionState, StoredCookie, StoredSession, decrypt_text, decrypt_text_aad,
    encrypt_text_aad, login_with_password, parse_handoff_payload, refresh_csrf_token,
    session_from_cookies, verify_session,
};
use vundabar_types::{
    Ao3HandoffRequest, Ao3ImportRequest, Ao3ImportResponse, Ao3LoginRequest, Ao3PingResponse,
    Ao3SearchQuery, Ao3SearchResponse, Ao3SessionStatus, Ao3TokenResponse, Ao3WorkDetail,
    ApiKeyScope, ErrorCode, ServerSettingsDto,
};

use crate::auth::extractors::AuthUser;
use crate::db::now_ms;
use crate::error::{AppError, AppResult};
use crate::http::extract::{ApiJson, ApiQuery};
use crate::read::ao3_store::{
    SessionRow, UpsertSessionParams, cached_chapter_titles, cached_search, cached_work_card,
    delete_session_row, load_session_row, local_work_id_for_external, local_work_ids_for_external,
    persist_import, upsert_session_row,
};
use crate::read::ao3_tag_cache::harvest_work_cards;
use crate::settings::load_settings;
use crate::state::AppState;

const KEY_VERSION_AAD: i64 = 2;

/// Routes for the AO3 module.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/v1/read/ao3/session",
            get(get_session).delete(clear_session),
        )
        .route("/api/v1/read/ao3/session/handoff", post(handoff_session))
        .route("/api/v1/read/ao3/session/cookies", post(import_cookie_file))
        .route("/api/v1/read/ao3/session/login", post(login_session))
        .route("/api/v1/read/ao3/session/ping", post(ping_session))
        .route("/api/v1/read/ao3/session/token", post(refresh_token))
        .route("/api/v1/read/ao3/search", get(search))
        .route("/api/v1/read/ao3/works/{ao3_id}", get(get_work))
        .route("/api/v1/read/ao3/works/{ao3_id}/import", post(import_work))
}

fn session_aad(account_id: i64) -> String {
    format!("vundabar/ao3-session/{account_id}")
}

fn now_secs() -> i64 {
    crate::db::now_secs()
}

pub(crate) fn disabled_error() -> AppError {
    AppError::new(ErrorCode::ServiceUnavailable, "AO3 integration is disabled")
}

fn map_handoff_error(err: HandoffError) -> AppError {
    AppError::validation(err.to_string())
}

fn validate_ao3_id(ao3_id: &str) -> AppResult<()> {
    let trimmed = ao3_id.trim();
    if trimmed.is_empty() || trimmed.len() > 20 || !trimmed.chars().all(|c| c.is_ascii_digit()) {
        return Err(AppError::bad_request("invalid AO3 work id"));
    }
    Ok(())
}

fn session_status(
    settings: &ServerSettingsDto,
    row: Option<&SessionRow>,
    has_user_agent: bool,
) -> Ao3SessionStatus {
    let configured = settings.ao3.enabled && !settings.ao3.base_url.trim().is_empty();
    match row {
        Some(row) => Ao3SessionStatus {
            configured,
            authenticated: row.authenticated,
            username: row.username.clone(),
            updated_at: Some(row.updated_at),
            has_session: true,
            state: row.state.clone(),
            pseuds: row.pseuds.clone(),
            verified_at: row.verified_at,
            source: Some(row.source.clone()),
            has_user_agent,
        },
        None => Ao3SessionStatus {
            configured,
            authenticated: false,
            username: None,
            updated_at: None,
            has_session: false,
            state: SessionState::LoggedOut.as_str().to_owned(),
            pseuds: Vec::new(),
            verified_at: None,
            source: None,
            has_user_agent: false,
        },
    }
}

pub(crate) async fn load_key(state: &AppState) -> AppResult<SessionKey> {
    let data_dir = state.config.data_dir.clone();
    let joined = tokio::task::spawn_blocking(move || SessionKey::load_or_create(&data_dir)).await;
    match joined {
        Ok(Ok(key)) => Ok(key),
        Ok(Err(err)) => {
            tracing::error!(error = %err, "AO3 key material unavailable");
            Err(AppError::internal("secret storage unavailable"))
        }
        Err(err) => {
            tracing::error!(error = %err, "AO3 key loader task failed");
            Err(AppError::internal("secret storage unavailable"))
        }
    }
}

async fn store_stored_session(
    state: &AppState,
    account_id: i64,
    session: &StoredSession,
    username: Option<&str>,
    session_state: SessionState,
    pseuds: &[String],
    verified_at: Option<i64>,
) -> AppResult<()> {
    let payload = serde_json::to_string(session)
        .map_err(|_| AppError::internal("failed to encode AO3 session"))?;
    let secret = SecretString::new(payload);
    let key = load_key(state).await?;
    let aad = session_aad(account_id);
    let encrypted = encrypt_text_aad(&key, secret.expose(), aad.as_bytes()).map_err(|err| {
        tracing::error!(error = %err, "AO3 session encryption failed");
        AppError::internal("secret storage unavailable")
    })?;
    let authenticated = matches!(session_state, SessionState::Active | SessionState::Imported);
    let source = session.source.as_deref().unwrap_or("cookies");
    upsert_session_row(
        &state.db,
        &UpsertSessionParams {
            account_id,
            ciphertext: &encrypted.ciphertext,
            nonce: &encrypted.nonce,
            key_version: KEY_VERSION_AAD,
            username,
            authenticated,
            state: session_state.as_str(),
            pseuds,
            verified_at,
            source,
            updated_at: now_ms(),
        },
    )
    .await
}

/// Decrypt the stored `StoredSession` (supporting both legacy `key_version = 1`
/// without AAD and `key_version = 2` with account-bound AAD).
async fn load_stored_session(
    state: &AppState,
    account_id: i64,
) -> AppResult<Option<(SessionRow, StoredSession)>> {
    let Some(row) = load_session_row(&state.db, account_id).await? else {
        return Ok(None);
    };
    let key = load_key(state).await?;
    let plain = if row.key_version >= KEY_VERSION_AAD {
        let aad = session_aad(account_id);
        decrypt_text_aad(&key, &row.ciphertext, &row.nonce, aad.as_bytes())
    } else {
        decrypt_text(&key, &row.ciphertext, &row.nonce)
    };
    let plain = match plain {
        Ok(plain) => plain,
        Err(err) => {
            tracing::warn!(account_id, error = %err, "stored AO3 session could not be decrypted; treating as signed out");
            return Ok(None);
        }
    };
    let stored: StoredSession = match serde_json::from_str(plain.expose()) {
        Ok(stored) => stored,
        Err(_) => {
            tracing::warn!(
                account_id,
                "stored AO3 session payload was malformed; treating as signed out"
            );
            return Ok(None);
        }
    };
    Ok(Some((row, stored)))
}

pub(crate) async fn load_cookie_header(
    state: &AppState,
    account_id: i64,
) -> AppResult<Option<SecretString>> {
    let Some((_, stored)) = load_stored_session(state, account_id).await? else {
        return Ok(None);
    };
    let header = stored.cookie_header(now_secs());
    if header.is_empty() {
        return Ok(None);
    }
    Ok(Some(SecretString::new(header)))
}

pub(crate) fn build_client(state: &AppState, settings: &ServerSettingsDto) -> Ao3Client {
    let rpm = u32::try_from(settings.ao3.rate_limit_rpm.clamp(1, 120)).unwrap_or(20);
    let config = Ao3ClientConfig::new(
        settings.ao3.base_url.clone(),
        rpm,
        state.config.user_agent.clone(),
    )
    .with_allow_private(state.config.allow_private_provider_endpoints)
    .with_flaresolverr(settings.ao3.flaresolverr_url.clone());
    Ao3Client::new(config).with_governor(Arc::clone(&state.ao3_governor))
}

/// Map client failures to safe typed errors: bad ids → 400, everything upstream
/// → 502 `upstream_error` (never includes cookies or response bodies).
fn map_ao3_error(err: Ao3Error) -> AppError {
    match &err {
        Ao3Error::InvalidWorkId | Ao3Error::InvalidChapterRef => {
            return AppError::bad_request("invalid AO3 work id");
        }
        _ => {}
    }
    tracing::warn!(error = %err, "AO3 upstream request failed");
    let message = match &err {
        Ao3Error::Http(http) if http.is_ssrf() => "AO3 endpoint is not reachable".to_owned(),
        Ao3Error::Upstream { status } => format!("AO3 returned HTTP {status}"),
        Ao3Error::Challenge => "AO3 returned a challenge page".to_owned(),
        Ao3Error::Parse(_) => "AO3 page could not be parsed".to_owned(),
        _ => "AO3 request failed".to_owned(),
    };
    AppError::new(ErrorCode::UpstreamError, message)
}

/// `GET /api/v1/read/ao3/session`
async fn get_session(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
) -> AppResult<Json<Ao3SessionStatus>> {
    auth.require_scope(ApiKeyScope::ReadRead)?;
    let settings = load_settings(&state.db, &state.config).await?;
    let loaded = load_stored_session(&state, auth.account.id).await?;
    match loaded {
        Some((row, stored)) => Ok(Json(session_status(
            &settings,
            Some(&row),
            stored.user_agent.is_some(),
        ))),
        None => Ok(Json(session_status(&settings, None, false))),
    }
}

/// Shared handler for `/session/handoff` and `/session/cookies`.
async fn handle_handoff(
    state: Arc<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    body: Ao3HandoffRequest,
    default_mode: HandoffMode,
) -> AppResult<Json<Ao3SessionStatus>> {
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    auth.require_csrf(&headers)?;
    let settings = load_settings(&state.db, &state.config).await?;
    if !settings.ao3.enabled {
        return Err(disabled_error());
    }
    let mode = match body.mode.as_deref().map(str::trim) {
        Some("cookie_file") => HandoffMode::CookieFile,
        Some("handoff") => HandoffMode::Handoff,
        _ => default_mode,
    };

    let mut stored = if let Some(raw) = body
        .payload
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parse_handoff_payload(raw, mode).map_err(map_handoff_error)?
    } else if !body.cookies.is_empty() {
        let converted: Vec<StoredCookie> = body
            .cookies
            .into_iter()
            .map(|c| StoredCookie {
                name: c.name,
                value: c.value,
                domain: c.domain,
                expires: None,
            })
            .collect();
        session_from_cookies(converted, body.user_agent.clone(), None, "cookies", mode)
            .map_err(map_handoff_error)?
    } else {
        return Err(AppError::validation(
            "at least one non-empty AO3 cookie or handoff payload is required",
        ));
    };

    if stored.user_agent.is_none()
        && let Some(ua) = body
            .user_agent
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
    {
        stored.user_agent = vundabar_ao3::sanitize_user_agent(ua).map_err(map_handoff_error)?;
    }

    let username_hint = body
        .username_hint
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(ToOwned::to_owned);
    let complete = stored.is_complete(now_secs());
    let initial_state = if complete {
        SessionState::Imported
    } else {
        SessionState::SessionIncomplete
    };

    store_stored_session(
        &state,
        auth.account.id,
        &stored,
        username_hint.as_deref(),
        initial_state,
        &[],
        None,
    )
    .await?;
    let row = load_session_row(&state.db, auth.account.id).await?;
    Ok(Json(session_status(
        &settings,
        row.as_ref(),
        stored.user_agent.is_some(),
    )))
}

/// `POST /api/v1/read/ao3/session/handoff` — encrypt + store browser session.
async fn handoff_session(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    ApiJson(body): ApiJson<Ao3HandoffRequest>,
) -> AppResult<Json<Ao3SessionStatus>> {
    handle_handoff(state, auth, headers, body, HandoffMode::Handoff).await
}

/// `POST /api/v1/read/ao3/session/cookies` — cookie-file import (strips volatile edge cookies).
async fn import_cookie_file(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    ApiJson(body): ApiJson<Ao3HandoffRequest>,
) -> AppResult<Json<Ao3SessionStatus>> {
    handle_handoff(state, auth, headers, body, HandoffMode::CookieFile).await
}

/// `POST /api/v1/read/ao3/session/login` — username + password sign-in via
/// `/token_dispenser.json` + `POST /users/login`. Never returns `401` on AO3
/// auth rejection (uses `403 Forbidden` so the Web Shell does not log out).
async fn login_session(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    ApiJson(body): ApiJson<Ao3LoginRequest>,
) -> AppResult<Json<Ao3SessionStatus>> {
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    auth.require_csrf(&headers)?;
    let settings = load_settings(&state.db, &state.config).await?;
    if !settings.ao3.enabled {
        return Err(disabled_error());
    }
    let login = body.login.trim();
    if login.is_empty() || body.password.is_empty() {
        return Err(AppError::validation("AO3 login and password are required"));
    }
    let client = build_client(&state, &settings);
    let outcome = login_with_password(&client, login, &body.password, None)
        .await
        .map_err(map_ao3_error)?;
    if outcome.state != SessionState::Active {
        return Err(AppError::new(
            ErrorCode::Forbidden,
            "AO3 rejected the login credentials or returned an incomplete session",
        ));
    }
    store_stored_session(
        &state,
        auth.account.id,
        &outcome.session,
        outcome.username.as_deref(),
        SessionState::Active,
        &outcome.pseuds,
        Some(now_ms()),
    )
    .await?;
    let row = load_session_row(&state.db, auth.account.id).await?;
    Ok(Json(session_status(
        &settings,
        row.as_ref(),
        outcome.session.user_agent.is_some(),
    )))
}

/// `POST /api/v1/read/ao3/session/ping` — verify stored session live without
/// erasing cookies on transient errors.
async fn ping_session(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
) -> AppResult<Json<Ao3PingResponse>> {
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    auth.require_csrf(&headers)?;
    let settings = load_settings(&state.db, &state.config).await?;
    if !settings.ao3.enabled {
        return Err(disabled_error());
    }
    let Some((row, stored)) = load_stored_session(&state, auth.account.id).await? else {
        return Err(AppError::new(
            ErrorCode::Forbidden,
            "No AO3 session is stored for this account",
        ));
    };
    let client = build_client(&state, &settings);
    let outcome = verify_session(&client, &stored, row.username.as_deref())
        .await
        .map_err(map_ao3_error)?;
    let verified_at = (outcome.state == SessionState::Active).then_some(now_ms());
    store_stored_session(
        &state,
        auth.account.id,
        &outcome.updated_session,
        outcome.username.as_deref(),
        outcome.state,
        &outcome.pseuds,
        verified_at.or(row.verified_at),
    )
    .await?;
    let fresh = load_session_row(&state.db, auth.account.id).await?;
    Ok(Json(Ao3PingResponse {
        status: session_status(
            &settings,
            fresh.as_ref(),
            outcome.updated_session.user_agent.is_some(),
        ),
        latency_ms: outcome.latency_ms,
        message: outcome.message,
    }))
}

/// `POST /api/v1/read/ao3/session/token` — refresh CSRF token via `/token_dispenser.json`.
async fn refresh_token(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
) -> AppResult<Json<Ao3TokenResponse>> {
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    auth.require_csrf(&headers)?;
    let settings = load_settings(&state.db, &state.config).await?;
    if !settings.ao3.enabled {
        return Err(disabled_error());
    }
    let Some((row, stored)) = load_stored_session(&state, auth.account.id).await? else {
        return Err(AppError::new(
            ErrorCode::Forbidden,
            "No AO3 session is stored for this account",
        ));
    };
    let client = build_client(&state, &settings);
    let outcome = refresh_csrf_token(&client, &stored)
        .await
        .map_err(map_ao3_error)?;
    let state_enum = SessionState::parse(&row.state);
    store_stored_session(
        &state,
        auth.account.id,
        &outcome.updated_session,
        row.username.as_deref(),
        state_enum,
        &row.pseuds,
        row.verified_at,
    )
    .await?;
    let fresh = load_session_row(&state.db, auth.account.id).await?;
    Ok(Json(Ao3TokenResponse {
        status: session_status(
            &settings,
            fresh.as_ref(),
            outcome.updated_session.user_agent.is_some(),
        ),
        refreshed: outcome.refreshed,
    }))
}

/// `DELETE /api/v1/read/ao3/session` — forget stored cookies (key material is
/// kept so other encrypted secrets remain decryptable).
async fn clear_session(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
) -> AppResult<Json<Ao3SessionStatus>> {
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    auth.require_csrf(&headers)?;
    delete_session_row(&state.db, auth.account.id).await?;
    let settings = load_settings(&state.db, &state.config).await?;
    Ok(Json(session_status(&settings, None, false)))
}

/// `GET /api/v1/read/ao3/search?...` — remote search with cached fallback.
async fn search(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    ApiQuery(query): ApiQuery<Ao3SearchQuery>,
) -> AppResult<Json<Ao3SearchResponse>> {
    auth.require_scope(ApiKeyScope::ReadRead)?;
    let settings = load_settings(&state.db, &state.config).await?;
    if !settings.ao3.enabled {
        return Err(disabled_error());
    }
    let page = query.page.unwrap_or(1).clamp(1, 1000);
    let limit = query.limit.unwrap_or(20).clamp(1, 50);
    let client = build_client(&state, &settings);
    let cookie = load_cookie_header(&state, auth.account.id).await?;
    let non_empty = |value: &Option<String>| -> Option<String> {
        value
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    let ao3_query = Ao3Query {
        q: non_empty(&query.q),
        title: non_empty(&query.title),
        creator: non_empty(&query.creator),
        date: non_empty(&query.date),
        complete: non_empty(&query.complete),
        crossover: non_empty(&query.crossover),
        single_chapter: query.single_chapter,
        words: non_empty(&query.words),
        language: non_empty(&query.language),
        fandom: non_empty(&query.fandom),
        rating: non_empty(&query.rating),
        warnings: non_empty(&query.warnings),
        categories: non_empty(&query.categories),
        characters: non_empty(&query.characters),
        relationships: non_empty(&query.relationships),
        tag: non_empty(&query.tag),
        hits: non_empty(&query.hits),
        kudos: non_empty(&query.kudos),
        comments: non_empty(&query.comments),
        bookmarks: non_empty(&query.bookmarks),
        sort: non_empty(&query.sort),
        sort_direction: non_empty(&query.sort_direction),
        page,
    };
    match client
        .search(&ao3_query, cookie.as_ref().map(SecretString::expose))
        .await
    {
        Ok(mut results) => {
            if results.is_empty() {
                let cached = cached_search(&state.db, &query, limit).await?;
                if !cached.is_empty() {
                    return Ok(Json(Ao3SearchResponse {
                        results: cached,
                        page,
                        total: None,
                        source: "cache".to_owned(),
                        warning: Some("AO3 returned no results; showing cached works".to_owned()),
                    }));
                }
                return Ok(Json(Ao3SearchResponse {
                    results: Vec::new(),
                    page,
                    total: Some(0),
                    source: "remote".to_owned(),
                    warning: None,
                }));
            }
            if let Err(err) = harvest_work_cards(&state.db, &results, "search").await {
                tracing::warn!(error = %err, "failed to harvest tags from AO3 search");
            }
            let ids: Vec<String> = results.iter().map(|card| card.ao3_id.clone()).collect();
            let local_ids = local_work_ids_for_external(&state.db, &ids).await?;
            for card in &mut results {
                card.local_work_id = local_ids.get(&card.ao3_id).copied();
            }
            results.truncate(limit as usize);
            Ok(Json(Ao3SearchResponse {
                results,
                page,
                total: None,
                source: "remote".to_owned(),
                warning: None,
            }))
        }
        Err(err) => {
            tracing::warn!(error = %err, "AO3 search failed; falling back to cached works");
            let cached = cached_search(&state.db, &query, limit).await?;
            let total = i64::try_from(cached.len()).unwrap_or(i64::MAX);
            Ok(Json(Ao3SearchResponse {
                results: cached,
                page,
                total: Some(total),
                source: "cache".to_owned(),
                warning: Some("AO3 is unreachable; showing cached works".to_owned()),
            }))
        }
    }
}

/// `GET /api/v1/read/ao3/works/{ao3_id}` — remote work detail with cached
/// fallback; 502 `upstream_error` when both fail.
async fn get_work(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(ao3_id): Path<String>,
) -> AppResult<Json<Ao3WorkDetail>> {
    auth.require_scope(ApiKeyScope::ReadRead)?;
    validate_ao3_id(&ao3_id)?;
    let settings = load_settings(&state.db, &state.config).await?;
    if !settings.ao3.enabled {
        return Err(disabled_error());
    }
    let client = build_client(&state, &settings);
    let cookie = load_cookie_header(&state, auth.account.id).await?;
    match client
        .fetch_work(&ao3_id, cookie.as_ref().map(SecretString::expose))
        .await
    {
        Ok(page) => {
            let local_work_id = local_work_id_for_external(&state.db, &ao3_id).await?;
            let chapter_titles = if page.chapters.is_empty() {
                vec![page.work.title.clone()]
            } else {
                page.chapters
                    .iter()
                    .map(|chapter| chapter.title.clone())
                    .collect()
            };
            let mut work = page.work;
            if let Err(err) =
                harvest_work_cards(&state.db, std::slice::from_ref(&work), "work").await
            {
                tracing::warn!(error = %err, "failed to harvest tags from AO3 work");
            }
            work.local_work_id = local_work_id;
            Ok(Json(Ao3WorkDetail {
                work,
                chapter_titles,
                local_work_id,
            }))
        }
        Err(err) => {
            tracing::warn!(ao3_id = %ao3_id, error = %err, "AO3 work fetch failed; trying cache");
            if let Some(card) = cached_work_card(&state.db, &ao3_id).await? {
                let local_work_id = card.local_work_id;
                let chapter_titles = match local_work_id {
                    Some(work_id) => {
                        let titles = cached_chapter_titles(&state.db, work_id).await?;
                        if titles.is_empty() {
                            vec![card.title.clone()]
                        } else {
                            titles
                        }
                    }
                    None => vec![card.title.clone()],
                };
                return Ok(Json(Ao3WorkDetail {
                    work: card,
                    chapter_titles,
                    local_work_id,
                }));
            }
            Err(map_ao3_error(err))
        }
    }
}

/// `POST /api/v1/read/ao3/works/{ao3_id}/import` — fetch work + chapters,
/// sanitize and persist locally. The optional `Ao3ImportRequest` body is
/// accepted (empty body or `{}` both work).
async fn import_work(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(ao3_id): Path<String>,
    body: Bytes,
) -> AppResult<Json<Ao3ImportResponse>> {
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    auth.require_csrf(&headers)?;
    auth.require_scope(ApiKeyScope::ReadRead)?;
    validate_ao3_id(&ao3_id)?;
    if !body.is_empty() {
        let _request: Ao3ImportRequest = serde_json::from_slice(&body)
            .map_err(|_| AppError::validation("invalid request body"))?;
    }
    let settings = load_settings(&state.db, &state.config).await?;
    if !settings.ao3.enabled {
        return Err(disabled_error());
    }
    let client = build_client(&state, &settings);
    let cookie = load_cookie_header(&state, auth.account.id).await?;
    let fetched = client
        .fetch_work_with_chapters(&ao3_id, cookie.as_ref().map(SecretString::expose))
        .await
        .map_err(map_ao3_error)?;
    if fetched.chapters.is_empty() {
        return Err(AppError::new(
            ErrorCode::UpstreamError,
            "AO3 work had no chapters to import",
        ));
    }
    let outcome = persist_import(&state, auth.account.id, &ao3_id, &fetched).await?;
    if let Err(err) =
        harvest_work_cards(&state.db, std::slice::from_ref(&fetched.work), "import").await
    {
        tracing::warn!(error = %err, "failed to harvest tags from imported AO3 work");
    }
    Ok(Json(Ao3ImportResponse {
        local_work_id: outcome.local_work_id,
        title: outcome.title,
        chapter_count: outcome.chapter_count,
    }))
}
