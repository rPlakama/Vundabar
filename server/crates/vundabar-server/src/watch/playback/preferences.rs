//! Per-account Watch playback preferences (`GET|PUT
//! /api/v1/watch/playback/preferences`), kept 100% backward compatible by
//! bridging directly to the unified [`crate::preferences`] store (no dual-write
//! divergence, no schema migration).
//!
//! Legacy `account_settings` rows stored under [`PREFERENCES_KEY`] are read as
//! the initial fallback by [`crate::preferences`] when no unified row exists.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::routing::get;
use axum::{Json, Router};
use vundabar_types::{ApiKeyScope, PlaybackPreferencesDto};

use crate::auth::extractors::AuthUser;
use crate::db::Db;
use crate::error::{AppError, AppResult};
use crate::state::AppState;

use super::language::{self, LanguageTagError};

/// Legacy `account_settings.key` consulted as a fallback when no unified
/// `account.preferences.v1` row exists yet.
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

/// Load one account's playback preferences from the unified preferences store
/// (with legacy `watch.playback.preferences` fallback).
pub async fn load_preferences(db: &Db, account_id: i64) -> AppResult<PlaybackPreferencesDto> {
    crate::preferences::load_playback_prefs(db, account_id).await
}

/// Persist one account's normalized playback preferences into the unified
/// preferences store.
pub async fn save_preferences(
    db: &Db,
    account_id: i64,
    preferences: &PlaybackPreferencesDto,
) -> AppResult<()> {
    crate::preferences::save_playback_prefs(db, account_id, preferences).await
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

pub(crate) fn normalize_preferences(
    preferences: PlaybackPreferencesDto,
) -> AppResult<PlaybackPreferencesDto> {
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
