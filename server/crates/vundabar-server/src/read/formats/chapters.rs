//! `GET /api/v1/read/works/{id}/chapters/{idx}` — sanitized reflowable chapter
//! content with optional cached translation.
//!
//! Query parameters: `?lang=xx` selects a cached translation from
//! `library.db:translation_cache(work_id, chapter_idx, target_language)`; when
//! found the response carries the translated HTML (`translated: true`,
//! `translated_lang: Some(xx)`) and, with `?original=1`, the original HTML in
//! `original_html`. Without a matching translation (or without `lang`) the
//! original chapter from `media.db:chapter_cache` is returned with
//! `translated: false`. `?original=1` alone returns the original.
//!
//! Chapter content is read from `chapter_cache` for every work source (local
//! reflowable files and AO3 imports); `read_chapters` supplies the listing
//! index/title/word count and `total_chapters`. `resources_base` is
//! `Some("/api/v1/read/works/{id}/resources/")` for EPUB works only.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use serde::Deserialize;
use sqlx::Row;
use vundabar_types::ReadChapterContent;

use super::media;
use super::sanitize::count_words;
use crate::auth::extractors::AuthUser;
use crate::error::{AppError, AppResult};
use crate::http::extract::ApiQuery;
use crate::read::access;
use crate::state::AppState;

/// Query parameters for the chapter endpoint.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ChapterQuery {
    /// Target language for a cached translation, e.g. `en` / `pt-BR`.
    #[serde(default)]
    pub lang: Option<String>,
    /// `1` to include `original_html` alongside a translated chapter.
    #[serde(default)]
    pub original: Option<u8>,
}

/// `GET /api/v1/read/works/{id}/chapters/{idx}`
pub async fn get_chapter(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path((id, idx)): Path<(i64, i64)>,
    ApiQuery(query): ApiQuery<ChapterQuery>,
) -> AppResult<Json<ReadChapterContent>> {
    let (work, _library) = access::require_work_access(&state.db, &auth, id).await?;
    if idx < 0 {
        return Err(AppError::not_found("chapter not found"));
    }

    let Some(cached) = media::load_chapter_cache(&state.db, work.id, idx).await? else {
        return Err(AppError::not_found("chapter not found"));
    };
    let index_row = sqlx::query(
        "SELECT title, word_count FROM read_chapters WHERE work_id = ?1 AND chapter_idx = ?2",
    )
    .bind(work.id)
    .bind(idx)
    .fetch_optional(state.db.library())
    .await?;
    let (list_title, list_word_count) = match index_row {
        Some(row) => (
            Some(row.try_get::<String, _>("title")?),
            Some(row.try_get::<i64, _>("word_count")?),
        ),
        None => (None, None),
    };
    let title = list_title
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| cached.title.clone());
    let original_word_count = list_word_count.unwrap_or(cached.word_count);

    let total_chapters = total_chapter_count(&state, work.id).await?;
    let include_original = query.original.unwrap_or(0) != 0;
    let language = query
        .lang
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(crate::read::translation_resolver::normalized_target_fallback)
        .filter(|value| !value.is_empty());

    let mut html = cached.content_html.clone();
    let mut word_count = original_word_count;
    let mut translated = false;
    let mut translated_lang: Option<String> = None;
    let mut original_html: Option<String> = None;

    if let Some(language) = language
        && let Some(row) =
            media::load_translation(&state.db, work.id, idx, &language, auth.account.id).await?
    {
        let original = cached.content_html.clone();
        html = row.content_html;
        translated = true;
        translated_lang = Some(row.target_language);
        word_count = count_words(&html);
        if include_original {
            original_html = Some(original);
        }
    }

    let resources_base = if work.format == "epub" {
        Some(format!("/api/v1/read/works/{}/resources/", work.id))
    } else {
        None
    };

    Ok(Json(ReadChapterContent {
        work_id: work.id,
        index: idx,
        title,
        html,
        word_count,
        total_chapters,
        resources_base,
        translated,
        translated_lang,
        original_html,
    }))
}

async fn total_chapter_count(state: &Arc<AppState>, work_id: i64) -> AppResult<i64> {
    let indexed: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM read_chapters WHERE work_id = ?1")
        .bind(work_id)
        .fetch_one(state.db.library())
        .await?;
    if indexed > 0 {
        return Ok(indexed);
    }
    let cached: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM chapter_cache WHERE work_id = ?1")
        .bind(work_id)
        .fetch_one(state.db.media())
        .await?;
    Ok(cached)
}
