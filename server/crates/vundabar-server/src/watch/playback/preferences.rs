//! Per-account Watch playback preferences (`GET|PUT
//! /api/v1/watch/playback/preferences`), stored as one JSON row in the existing
//! `account_settings` table under [`PREFERENCES_KEY`] (no schema migration).
//!
//! Reads and writes are each a single SQL statement; missing or corrupt stored
//! values fall back to [`PlaybackPreferencesDto::default`].

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::routing::get;
use axum::{Json, Router};
use sqlx::Row;
use vundabar_types::{ApiKeyScope, PlaybackPreferencesDto};

use crate::auth::extractors::AuthUser;
use crate::db::{Db, now_ms};
use crate::error::{AppError, AppResult};
use crate::state::AppState;

use super::language::{self, LanguageTagError};

/// Stable `account_settings.key` holding the JSON-encoded preferences row.
pub const PREFERENCES_KEY: &str = "watch.playback.preferences";

/// Preferences routes (mounted under `/api/v1`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new().route(
        "/api/v1/watch/playback/preferences",
        get(get_preferences).put(put_preferences),
    )
}

/// GET `/api/v1/watch/playback/preferences` — the caller's preferences
/// (`read:watch`); defaults when nothing valid is stored.
async fn get_preferences(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
) -> AppResult<Json<PlaybackPreferencesDto>> {
    auth.require_scope(ApiKeyScope::ReadWatch)?;
    let preferences = load_preferences(&state.db, auth.account.id).await?;
    Ok(Json(preferences))
}

/// PUT `/api/v1/watch/playback/preferences` — validate/normalize and persist
/// the caller's preferences (`write:progress` + CSRF for cookie sessions).
async fn put_preferences(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<Json<PlaybackPreferencesDto>> {
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    auth.require_csrf(&headers)?;
    let parsed = parse_preferences_body(&body)?;
    let normalized = normalize_preferences(parsed)?;
    save_preferences(&state.db, auth.account.id, &normalized).await?;
    Ok(Json(normalized))
}

/// Load one account's preferences; missing, malformed or invalid stored data
/// yields the defaults.
pub async fn load_preferences(db: &Db, account_id: i64) -> AppResult<PlaybackPreferencesDto> {
    let row = sqlx::query("SELECT value FROM account_settings WHERE account_id = ?1 AND key = ?2")
        .bind(account_id)
        .bind(PREFERENCES_KEY)
        .fetch_optional(db.library())
        .await?;
    let Some(row) = row else {
        return Ok(PlaybackPreferencesDto::default());
    };
    let raw: String = row.try_get("value")?;
    let parsed = serde_json::from_str::<PlaybackPreferencesDto>(&raw).ok();
    let normalized = parsed.and_then(|preferences| normalize_preferences(preferences).ok());
    Ok(normalized.unwrap_or_default())
}

/// Persist one account's normalized preferences (single upsert statement).
pub async fn save_preferences(
    db: &Db,
    account_id: i64,
    preferences: &PlaybackPreferencesDto,
) -> AppResult<()> {
    let value = serde_json::to_string(preferences)?;
    sqlx::query(
        "INSERT INTO account_settings (account_id, key, value, updated_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(account_id, key) DO UPDATE SET
           value = excluded.value,
           updated_at = excluded.updated_at",
    )
    .bind(account_id)
    .bind(PREFERENCES_KEY)
    .bind(value)
    .bind(now_ms())
    .execute(db.library())
    .await?;
    Ok(())
}

/// Accept an empty body as defaults; malformed JSON maps to the typed
/// validation envelope instead of axum's plain-text rejection.
fn parse_preferences_body(body: &Bytes) -> AppResult<PlaybackPreferencesDto> {
    if body.iter().all(|byte| byte.is_ascii_whitespace()) {
        return Ok(PlaybackPreferencesDto::default());
    }
    serde_json::from_slice::<PlaybackPreferencesDto>(body)
        .map_err(|err| AppError::validation(format!("invalid playback preferences: {err}")))
}

fn normalize_preferences(preferences: PlaybackPreferencesDto) -> AppResult<PlaybackPreferencesDto> {
    Ok(PlaybackPreferencesDto {
        audio_language: normalize_language_field(preferences.audio_language, "audio_language")?,
        subtitle_language: normalize_language_field(
            preferences.subtitle_language,
            "subtitle_language",
        )?,
        subtitle_mode: preferences.subtitle_mode,
        auto_play_next: preferences.auto_play_next,
    })
}

fn normalize_language_field(value: Option<String>, field: &str) -> AppResult<Option<String>> {
    let Some(raw) = value else {
        return Ok(None);
    };
    language::normalize_preference_tag(&raw).map_err(|error| preference_field_error(field, error))
}

fn preference_field_error(field: &str, error: LanguageTagError) -> AppError {
    AppError::validation(format!(
        "invalid playback preference '{field}': {}",
        error.as_str()
    ))
    .with_details(serde_json::json!({
        "field": field,
        "reason": error.as_str(),
    }))
}
