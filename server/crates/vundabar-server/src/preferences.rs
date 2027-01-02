//! Synchronized per-account user preferences (`GET|PATCH /api/v1/account/preferences`).
//!
//! Stored as one JSON row per account in the existing `account_settings` table
//! under [`USER_PREFERENCES_KEY`] (zero schema migrations). When an account has
//! no unified row yet, reads fall back to the legacy
//! `watch.playback.preferences` row for the `playback` subsection.
//!
//! `translation_prefs` remains completely separate.

use std::sync::Arc;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use sqlx::{Row, SqliteConnection};
use vundabar_types::{
    ApiKeyScope, ErrorCode, PREFERENCES_MAX_BODY_BYTES, PREFERENCES_SCHEMA_VERSION,
    PlaybackPreferencesDto, PlaybackPreferencesPatchDto, SubtitleStylePreferencesDto,
    SubtitleStylePreferencesPatchDto, ThemePreferencesDto, ThemePreferencesPatchDto,
    UserPreferencesDto, UserPreferencesPatchDto,
};

use crate::auth::extractors::AuthUser;
use crate::db::{Db, now_ms};
use crate::error::{AppError, AppResult};
use crate::http::response::etag_matches;
use crate::settings::is_hex_color;
use crate::state::AppState;
use crate::watch::playback::language::{self, LanguageTagError};
use crate::watch::playback::preferences::{
    PREFERENCES_KEY as LEGACY_PLAYBACK_PREFERENCES_KEY,
    normalize_preferences as normalize_playback_preferences,
};

/// Stable `account_settings.key` holding the unified preferences JSON document.
pub const USER_PREFERENCES_KEY: &str = "account.preferences.v1";

/// Cache policy for `/api/v1/account/preferences` success/304 responses.
pub const PREFERENCES_CACHE_CONTROL: &str = "private, no-cache";

/// Preferences routes (mounted under `/api/v1`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new().route(
        "/api/v1/account/preferences",
        get(get_preferences).patch(patch_preferences),
    )
}

/// Strong ETag for an account's preference snapshot revision.
#[must_use]
pub fn preferences_etag(account_id: i64, revision: u64) -> String {
    format!("\"pref-{account_id}-r{revision}\"")
}

/// GET `/api/v1/account/preferences` — return the caller's preferences with
/// `ETag` and `Cache-Control: private, no-cache`; honors `If-None-Match`.
async fn get_preferences(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
) -> AppResult<Response> {
    let prefs = load_user_preferences(&state.db, auth.account.id).await?;
    preferences_response(Some(&headers), StatusCode::OK, auth.account.id, &prefs)
}

/// PATCH `/api/v1/account/preferences` — validate, optimistically guard with
/// `If-Match` / `base_revision`, field-merge, bump `revision`, and persist.
async fn patch_preferences(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<Response> {
    auth.require_scope(ApiKeyScope::WriteProgress)?;
    auth.require_csrf(&headers)?;
    let patch = parse_patch_body(&body)?;

    let mut tx = state.db.library().begin_with("BEGIN IMMEDIATE").await?;
    let current = load_user_preferences_conn(&mut tx, auth.account.id).await?;
    let current_etag = preferences_etag(auth.account.id, current.revision);

    if !check_if_match(&headers, &current_etag) {
        return Ok(revision_conflict_response(&current_etag, &current, None));
    }
    if let Some(expected_rev) = patch.base_revision
        && expected_rev != current.revision
    {
        return Ok(revision_conflict_response(
            &current_etag,
            &current,
            Some(expected_rev),
        ));
    }

    let (mut next, changed_sections) = apply_patch(&current, patch)?;
    let next_revision = current
        .revision
        .checked_add(1)
        .ok_or_else(|| AppError::internal("preferences revision overflow"))?;
    next.schema_version = PREFERENCES_SCHEMA_VERSION;
    next.revision = next_revision;
    next.updated_at = now_ms();

    save_user_preferences_conn(&mut tx, auth.account.id, &next).await?;
    tx.commit().await?;
    state.db.bump_write_epoch();

    tracing::info!(
        account_id = auth.account.id,
        revision = next.revision,
        sections = ?changed_sections,
        "account preferences updated"
    );

    preferences_response(None, StatusCode::OK, auth.account.id, &next)
}

/// Load one account's unified preferences, falling back to the legacy
/// `watch.playback.preferences` row when no unified row exists yet.
pub async fn load_user_preferences(db: &Db, account_id: i64) -> AppResult<UserPreferencesDto> {
    let mut conn = db.library().acquire().await?;
    load_user_preferences_conn(&mut conn, account_id).await
}

/// Load the `playback` subsection for the legacy Watch playback preferences API.
pub async fn load_playback_prefs(db: &Db, account_id: i64) -> AppResult<PlaybackPreferencesDto> {
    Ok(load_user_preferences(db, account_id).await?.playback)
}

/// Persist an updated `playback` subsection into the unified preferences row
/// (single source of truth; avoids dual-write divergence with legacy rows).
pub async fn save_playback_prefs(
    db: &Db,
    account_id: i64,
    playback: &PlaybackPreferencesDto,
) -> AppResult<()> {
    let normalized = normalize_playback_preferences(playback.clone())?;
    let mut tx = db.library().begin_with("BEGIN IMMEDIATE").await?;
    let mut current = load_user_preferences_conn(&mut tx, account_id).await?;
    let next_revision = current
        .revision
        .checked_add(1)
        .ok_or_else(|| AppError::internal("preferences revision overflow"))?;
    current.schema_version = PREFERENCES_SCHEMA_VERSION;
    current.revision = next_revision;
    current.updated_at = now_ms();
    current.playback = normalized;
    save_user_preferences_conn(&mut tx, account_id, &current).await?;
    tx.commit().await?;
    db.bump_write_epoch();

    tracing::info!(
        account_id,
        revision = current.revision,
        sections = ?["playback"],
        "account preferences updated"
    );
    Ok(())
}

async fn load_user_preferences_conn(
    conn: &mut SqliteConnection,
    account_id: i64,
) -> AppResult<UserPreferencesDto> {
    let row = sqlx::query("SELECT value FROM account_settings WHERE account_id = ?1 AND key = ?2")
        .bind(account_id)
        .bind(USER_PREFERENCES_KEY)
        .fetch_optional(&mut *conn)
        .await?;
    if let Some(row) = row {
        let raw: String = row.try_get("value")?;
        if let Ok(parsed) = serde_json::from_str::<UserPreferencesDto>(&raw) {
            return Ok(sanitize_stored_preferences(parsed));
        }
    }
    let playback = load_legacy_playback_conn(conn, account_id).await?;
    Ok(UserPreferencesDto {
        playback,
        ..UserPreferencesDto::default()
    })
}

async fn load_legacy_playback_conn(
    conn: &mut SqliteConnection,
    account_id: i64,
) -> AppResult<PlaybackPreferencesDto> {
    let row = sqlx::query("SELECT value FROM account_settings WHERE account_id = ?1 AND key = ?2")
        .bind(account_id)
        .bind(LEGACY_PLAYBACK_PREFERENCES_KEY)
        .fetch_optional(&mut *conn)
        .await?;
    let Some(row) = row else {
        return Ok(PlaybackPreferencesDto::default());
    };
    let raw: String = row.try_get("value")?;
    let parsed = serde_json::from_str::<PlaybackPreferencesDto>(&raw).ok();
    let normalized = parsed.and_then(|prefs| normalize_playback_preferences(prefs).ok());
    Ok(normalized.unwrap_or_default())
}

async fn save_user_preferences_conn(
    conn: &mut SqliteConnection,
    account_id: i64,
    prefs: &UserPreferencesDto,
) -> AppResult<()> {
    let value = serde_json::to_string(prefs)?;
    sqlx::query(
        "INSERT INTO account_settings (account_id, key, value, updated_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(account_id, key) DO UPDATE SET
           value = excluded.value,
           updated_at = excluded.updated_at",
    )
    .bind(account_id)
    .bind(USER_PREFERENCES_KEY)
    .bind(value)
    .bind(prefs.updated_at)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

fn sanitize_stored_preferences(mut prefs: UserPreferencesDto) -> UserPreferencesDto {
    prefs.schema_version = PREFERENCES_SCHEMA_VERSION;
    prefs.ui_language = prefs
        .ui_language
        .and_then(|raw| language::normalize_preference_tag(&raw).ok().flatten());
    prefs.theme.accent_hex = prefs
        .theme
        .accent_hex
        .filter(|raw| is_lowercase_hex_color(raw));
    prefs.playback.audio_language = prefs
        .playback
        .audio_language
        .and_then(|raw| language::normalize_preference_tag(&raw).ok().flatten());
    prefs.playback.subtitle_language = prefs
        .playback
        .subtitle_language
        .and_then(|raw| language::normalize_preference_tag(&raw).ok().flatten());
    prefs
}

fn parse_patch_body(body: &Bytes) -> AppResult<UserPreferencesPatchDto> {
    if body.len() > PREFERENCES_MAX_BODY_BYTES {
        return Err(AppError::new(
            ErrorCode::PayloadTooLarge,
            format!("preferences payload exceeds {PREFERENCES_MAX_BODY_BYTES} bytes"),
        ));
    }
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(UserPreferencesPatchDto::default());
    }
    serde_json::from_slice::<UserPreferencesPatchDto>(body)
        .map_err(|err| AppError::validation(format!("invalid preferences patch: {err}")))
}

/// Strict RFC 9110 strong comparison for `If-Match` against our strong ETag.
/// Returns `true` when no `If-Match` header is sent.
fn check_if_match(headers: &HeaderMap, current_etag: &str) -> bool {
    let mut saw_header = false;
    for value in headers.get_all(header::IF_MATCH) {
        saw_header = true;
        let Ok(raw) = value.to_str() else {
            return false;
        };
        let matched = raw.split(',').any(|candidate| {
            let candidate = candidate.trim();
            candidate == "*" || candidate == current_etag
        });
        if matched {
            return true;
        }
    }
    !saw_header
}

fn revision_conflict_response(
    current_etag: &str,
    current: &UserPreferencesDto,
    expected_revision: Option<u64>,
) -> Response {
    let mut response = revision_conflict_error(current, expected_revision).into_response();
    stamp_preferences_headers(response.headers_mut(), current_etag, false);
    response
}

fn revision_conflict_error(
    current: &UserPreferencesDto,
    expected_revision: Option<u64>,
) -> AppError {
    let mut details = serde_json::json!({
        "reason": "revision_mismatch",
        "current_revision": current.revision,
        "current": current,
    });
    if let Some(expected) = expected_revision
        && let Some(map) = details.as_object_mut()
    {
        map.insert("expected_revision".to_owned(), serde_json::json!(expected));
    }
    AppError::conflict("preferences revision mismatch").with_details(details)
}

fn apply_patch(
    current: &UserPreferencesDto,
    patch: UserPreferencesPatchDto,
) -> AppResult<(UserPreferencesDto, Vec<&'static str>)> {
    let mut next = current.clone();
    let mut changed = Vec::new();

    if let Some(ui_language) = patch.ui_language {
        next.ui_language = match ui_language {
            None => None,
            Some(raw) => normalize_language_value(&raw, "ui_language")?,
        };
        changed.push("ui_language");
    }
    if let Some(theme_patch) = patch.theme
        && apply_theme_patch(&mut next.theme, theme_patch)?
    {
        changed.push("theme");
    }
    if let Some(playback_patch) = patch.playback
        && apply_playback_patch(&mut next.playback, playback_patch)?
    {
        changed.push("playback");
    }
    if let Some(subtitles_patch) = patch.subtitles
        && apply_subtitles_patch(&mut next.subtitles, subtitles_patch)
    {
        changed.push("subtitles");
    }

    Ok((next, changed))
}

fn apply_theme_patch(
    target: &mut ThemePreferencesDto,
    patch: ThemePreferencesPatchDto,
) -> AppResult<bool> {
    let mut touched = false;
    if let Some(mode) = patch.mode {
        target.mode = mode;
        touched = true;
    }
    if let Some(amoled_dark) = patch.amoled_dark {
        target.amoled_dark = amoled_dark;
        touched = true;
    }
    if let Some(accent_hex) = patch.accent_hex {
        target.accent_hex = match accent_hex {
            None => None,
            Some(raw) => Some(normalize_accent_hex(&raw)?),
        };
        touched = true;
    }
    if let Some(dynamic_cover_palette) = patch.dynamic_cover_palette {
        target.dynamic_cover_palette = dynamic_cover_palette;
        touched = true;
    }
    Ok(touched)
}

fn apply_playback_patch(
    target: &mut PlaybackPreferencesDto,
    patch: PlaybackPreferencesPatchDto,
) -> AppResult<bool> {
    let mut touched = false;
    if let Some(audio_language) = patch.audio_language {
        target.audio_language = match audio_language {
            None => None,
            Some(raw) => normalize_language_value(&raw, "playback.audio_language")?,
        };
        touched = true;
    }
    if let Some(subtitle_language) = patch.subtitle_language {
        target.subtitle_language = match subtitle_language {
            None => None,
            Some(raw) => normalize_language_value(&raw, "playback.subtitle_language")?,
        };
        touched = true;
    }
    if let Some(subtitle_mode) = patch.subtitle_mode {
        target.subtitle_mode = subtitle_mode;
        touched = true;
    }
    if let Some(auto_play_next) = patch.auto_play_next {
        target.auto_play_next = auto_play_next;
        touched = true;
    }
    Ok(touched)
}

fn apply_subtitles_patch(
    target: &mut SubtitleStylePreferencesDto,
    patch: SubtitleStylePreferencesPatchDto,
) -> bool {
    let mut touched = false;
    if let Some(mode) = patch.mode {
        target.mode = mode;
        touched = true;
    }
    if let Some(text_size) = patch.text_size {
        target.text_size = text_size;
        touched = true;
    }
    if let Some(font_family) = patch.font_family {
        target.font_family = font_family;
        touched = true;
    }
    if let Some(text_weight) = patch.text_weight {
        target.text_weight = text_weight;
        touched = true;
    }
    if let Some(text_color) = patch.text_color {
        target.text_color = text_color;
        touched = true;
    }
    if let Some(edge_style) = patch.edge_style {
        target.edge_style = edge_style;
        touched = true;
    }
    if let Some(background) = patch.background {
        target.background = background;
        touched = true;
    }
    if let Some(position) = patch.position {
        target.position = position;
        touched = true;
    }
    if let Some(prefer_plain_subtitles) = patch.prefer_plain_subtitles {
        target.prefer_plain_subtitles = prefer_plain_subtitles;
        touched = true;
    }
    touched
}

fn is_lowercase_hex_color(value: &str) -> bool {
    is_hex_color(value) && !value.bytes().any(|b| b.is_ascii_uppercase())
}

fn normalize_accent_hex(raw: &str) -> AppResult<String> {
    if !is_lowercase_hex_color(raw) {
        return Err(AppError::validation(
            "invalid preference 'theme.accent_hex': must be lowercase #rrggbb",
        )
        .with_details(serde_json::json!({
            "field": "theme.accent_hex",
            "reason": "must be lowercase #rrggbb",
        })));
    }
    Ok(raw.to_owned())
}

fn normalize_language_value(raw: &str, field: &str) -> AppResult<Option<String>> {
    language::normalize_preference_tag(raw).map_err(|error| language_field_error(field, error))
}

fn language_field_error(field: &str, error: LanguageTagError) -> AppError {
    AppError::validation(format!("invalid preference '{field}': {}", error.as_str())).with_details(
        serde_json::json!({
            "field": field,
            "reason": error.as_str(),
        }),
    )
}

fn preferences_response(
    request_headers: Option<&HeaderMap>,
    status: StatusCode,
    account_id: i64,
    prefs: &UserPreferencesDto,
) -> AppResult<Response> {
    let etag = preferences_etag(account_id, prefs.revision);
    if let Some(req_headers) = request_headers
        && etag_matches(req_headers, &etag)
    {
        let mut response = StatusCode::NOT_MODIFIED.into_response();
        stamp_preferences_headers(response.headers_mut(), &etag, false);
        return Ok(response);
    }
    let body = serde_json::to_vec(prefs)?;
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    stamp_preferences_headers(response.headers_mut(), &etag, true);
    Ok(response)
}

fn stamp_preferences_headers(headers: &mut HeaderMap, etag: &str, include_content_type: bool) {
    if include_content_type {
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json; charset=utf-8"),
        );
    }
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(PREFERENCES_CACHE_CONTROL),
    );
    if let Ok(value) = HeaderValue::from_str(etag) {
        headers.insert(header::ETAG, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vundabar_types::{SubtitleMode, SubtitleStyleMode, SubtitleTextSize, ThemeMode};

    #[test]
    fn etag_format_and_if_match_checks() {
        let etag = preferences_etag(42, 7);
        assert_eq!(etag, "\"pref-42-r7\"");

        let mut headers = HeaderMap::new();
        assert!(check_if_match(&headers, &etag));

        headers.insert(header::IF_MATCH, HeaderValue::from_static("\"pref-42-r7\""));
        assert!(check_if_match(&headers, &etag));

        headers.insert(
            header::IF_MATCH,
            HeaderValue::from_static("\"pref-42-r6\", \"pref-42-r7\""),
        );
        assert!(check_if_match(&headers, &etag));

        headers.insert(header::IF_MATCH, HeaderValue::from_static("*"));
        assert!(check_if_match(&headers, &etag));

        headers.insert(header::IF_MATCH, HeaderValue::from_static("\"pref-42-r6\""));
        assert!(!check_if_match(&headers, &etag));

        headers.insert(
            header::IF_MATCH,
            HeaderValue::from_static("W/\"pref-42-r7\""),
        );
        assert!(!check_if_match(&headers, &etag));
    }

    #[test]
    fn accent_hex_requires_strict_lowercase() {
        assert_eq!(
            normalize_accent_hex("#6750a4").ok().as_deref(),
            Some("#6750a4")
        );
        assert_eq!(
            normalize_accent_hex("#00ff99").ok().as_deref(),
            Some("#00ff99")
        );
        assert!(normalize_accent_hex("#6750A4").is_err());
        assert!(normalize_accent_hex("#fff").is_err());
        assert!(normalize_accent_hex("6750a4").is_err());
        assert!(normalize_accent_hex("#12345g").is_err());
        assert!(normalize_accent_hex("").is_err());
        assert!(normalize_accent_hex(" #6750a4 ").is_err());
    }

    #[test]
    fn parse_patch_enforces_body_size_cap() {
        let oversized = Bytes::from(vec![b' '; PREFERENCES_MAX_BODY_BYTES + 1]);
        let err = parse_patch_body(&oversized);
        assert!(err.is_err());
        if let Err(err) = err {
            assert_eq!(err.code, ErrorCode::PayloadTooLarge);
            assert_eq!(err.status(), StatusCode::PAYLOAD_TOO_LARGE);
        }

        let empty = Bytes::from_static(b"   ");
        assert_eq!(
            parse_patch_body(&empty).ok(),
            Some(UserPreferencesPatchDto::default())
        );
    }

    #[test]
    fn apply_patch_merges_fields_and_clears_nulls() {
        let current = UserPreferencesDto {
            ui_language: Some("en".to_owned()),
            theme: ThemePreferencesDto {
                mode: ThemeMode::Dark,
                accent_hex: Some("#6750a4".to_owned()),
                ..ThemePreferencesDto::default()
            },
            playback: PlaybackPreferencesDto {
                audio_language: Some("ja".to_owned()),
                subtitle_language: Some("en".to_owned()),
                ..PlaybackPreferencesDto::default()
            },
            ..UserPreferencesDto::default()
        };

        let patch: Result<UserPreferencesPatchDto, _> = serde_json::from_str(
            r##"{
                "account_id": 999999,
                "ui_language": null,
                "theme": { "accent_hex": "#11aa22" },
                "playback": { "audio_language": "ZH-Hant", "subtitle_mode": "smart" },
                "subtitles": { "mode": "large", "text_size": "extra_large" }
            }"##,
        );
        let Ok(patch) = patch else {
            return assert!(patch.is_ok());
        };
        let merged = apply_patch(&current, patch);
        assert!(merged.is_ok());
        if let Ok((next, sections)) = merged {
            assert_eq!(next.ui_language, None);
            assert_eq!(next.theme.mode, ThemeMode::Dark);
            assert_eq!(next.theme.accent_hex.as_deref(), Some("#11aa22"));
            assert_eq!(next.playback.audio_language.as_deref(), Some("zh-hant"));
            assert_eq!(next.playback.subtitle_language.as_deref(), Some("en"));
            assert_eq!(next.playback.subtitle_mode, SubtitleMode::Smart);
            assert_eq!(next.subtitles.mode, SubtitleStyleMode::Large);
            assert_eq!(next.subtitles.text_size, SubtitleTextSize::ExtraLarge);
            assert_eq!(
                sections,
                vec!["ui_language", "theme", "playback", "subtitles"]
            );
        }

        let bad_accent = UserPreferencesPatchDto {
            theme: Some(ThemePreferencesPatchDto {
                accent_hex: Some(Some("#AABBCC".to_owned())),
                ..ThemePreferencesPatchDto::default()
            }),
            ..UserPreferencesPatchDto::default()
        };
        assert!(apply_patch(&current, bad_accent).is_err());

        let bad_lang = UserPreferencesPatchDto {
            ui_language: Some(Some("en_US".to_owned())),
            ..UserPreferencesPatchDto::default()
        };
        assert!(apply_patch(&current, bad_lang).is_err());
    }

    #[test]
    fn preferences_response_sets_etag_cache_and_handles_304() {
        let prefs = UserPreferencesDto {
            revision: 3,
            ..UserPreferencesDto::default()
        };

        let ok_res = preferences_response(Some(&HeaderMap::new()), StatusCode::OK, 9, &prefs);
        assert!(ok_res.is_ok());
        if let Ok(res) = ok_res {
            assert_eq!(res.status(), StatusCode::OK);
            assert_eq!(
                res.headers()
                    .get(header::ETAG)
                    .and_then(|v| v.to_str().ok()),
                Some("\"pref-9-r3\"")
            );
            assert_eq!(
                res.headers()
                    .get(header::CACHE_CONTROL)
                    .and_then(|v| v.to_str().ok()),
                Some(PREFERENCES_CACHE_CONTROL)
            );
        }

        let mut inm = HeaderMap::new();
        inm.insert(
            header::IF_NONE_MATCH,
            HeaderValue::from_static("\"pref-9-r3\""),
        );
        let not_mod = preferences_response(Some(&inm), StatusCode::OK, 9, &prefs);
        assert!(not_mod.is_ok());
        if let Ok(res) = not_mod {
            assert_eq!(res.status(), StatusCode::NOT_MODIFIED);
            assert_eq!(
                res.headers()
                    .get(header::ETAG)
                    .and_then(|v| v.to_str().ok()),
                Some("\"pref-9-r3\"")
            );
            assert_eq!(
                res.headers()
                    .get(header::CACHE_CONTROL)
                    .and_then(|v| v.to_str().ok()),
                Some(PREFERENCES_CACHE_CONTROL)
            );
        }
    }

    #[tokio::test]
    async fn sqlite_round_trip_and_legacy_playback_fallback() {
        let Ok(tmp) = tempfile::tempdir() else {
            return;
        };
        let lib = tmp.path().join("library.db");
        let media = tmp.path().join("media.db");
        let Ok(db) = Db::open_paths(&lib, &media, 0).await else {
            return;
        };
        let inserted = sqlx::query(
            "INSERT INTO accounts (username, password_hash, role, disabled, created_at)
             VALUES ('alice', 'hash', 'member', 0, 1)",
        )
        .execute(db.library())
        .await;
        let Ok(done) = inserted else {
            db.shutdown().await;
            return;
        };
        let account_id = done.last_insert_rowid();

        let seeded_legacy = sqlx::query(
            "INSERT INTO account_settings (account_id, key, value, updated_at)
             VALUES (?1, ?2, ?3, 10)",
        )
        .bind(account_id)
        .bind(LEGACY_PLAYBACK_PREFERENCES_KEY)
        .bind(r#"{"audio_language":"jpn","subtitle_language":"eng","subtitle_mode":"smart","auto_play_next":false}"#)
        .execute(db.library())
        .await;
        assert!(seeded_legacy.is_ok());

        let loaded = load_user_preferences(&db, account_id).await;
        assert!(loaded.is_ok());
        if let Ok(prefs) = loaded {
            assert_eq!(prefs.revision, 0);
            assert_eq!(prefs.playback.audio_language.as_deref(), Some("jpn"));
            assert_eq!(prefs.playback.subtitle_language.as_deref(), Some("eng"));
            assert_eq!(prefs.playback.subtitle_mode, SubtitleMode::Smart);
            assert!(!prefs.playback.auto_play_next);
        }

        let updated = PlaybackPreferencesDto {
            audio_language: Some("en".to_owned()),
            subtitle_language: None,
            subtitle_mode: SubtitleMode::Off,
            auto_play_next: true,
        };
        assert!(save_playback_prefs(&db, account_id, &updated).await.is_ok());

        let after = load_user_preferences(&db, account_id).await;
        assert!(after.is_ok());
        if let Ok(prefs) = after {
            assert_eq!(prefs.revision, 1);
            assert_eq!(prefs.playback, updated);
        }
        assert_eq!(
            load_playback_prefs(&db, account_id).await.ok(),
            Some(updated)
        );
        db.shutdown().await;
    }
}
