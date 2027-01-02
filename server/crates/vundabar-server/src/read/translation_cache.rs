//! Scoped `translation_cache` persistence helpers.
//!
//! `scope_account_id = 0` denotes shared server-default route translations;
//! non-zero values isolate custom per-account routes.

use sqlx::Row;

use crate::db::{Db, now_ms};
use crate::error::AppResult;

pub(super) struct CachedTranslation {
    pub content_hash: String,
    pub config_fingerprint: String,
}

pub(super) struct CacheWriteParams<'a> {
    pub work_id: i64,
    pub chapter_idx: i64,
    pub source_language: &'a str,
    pub target_language: &'a str,
    pub provider: &'a str,
    pub model: &'a str,
    pub config_fingerprint: &'a str,
    pub scope_account_id: i64,
    pub content_hash: &'a str,
    pub content_html: &'a str,
}

pub(super) async fn load_cached_translation(
    db: &Db,
    work_id: i64,
    chapter_idx: i64,
    target_language: &str,
    config_fingerprint: &str,
    scope_account_id: i64,
) -> AppResult<Option<CachedTranslation>> {
    let row = sqlx::query(
        "SELECT content_hash, config_fingerprint FROM translation_cache
         WHERE work_id = ?1 AND chapter_idx = ?2
           AND target_language = ?3 COLLATE NOCASE
           AND config_fingerprint = ?4
           AND scope_account_id = ?5
         LIMIT 1",
    )
    .bind(work_id)
    .bind(chapter_idx)
    .bind(target_language)
    .bind(config_fingerprint)
    .bind(scope_account_id)
    .fetch_optional(db.library())
    .await?;
    match row {
        Some(row) => Ok(Some(CachedTranslation {
            content_hash: row.try_get("content_hash")?,
            config_fingerprint: row.try_get("config_fingerprint")?,
        })),
        None => Ok(None),
    }
}

pub(super) async fn store_cached_translation(
    db: &Db,
    params: &CacheWriteParams<'_>,
) -> AppResult<()> {
    let now = now_ms();
    sqlx::query(
        "INSERT INTO translation_cache (work_id, chapter_idx, target_language, provider, source_language, model, config_fingerprint, scope_account_id, content_hash, content_html, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)
         ON CONFLICT(work_id, chapter_idx, target_language, config_fingerprint, scope_account_id) DO UPDATE SET
            provider = excluded.provider,
            source_language = excluded.source_language,
            model = excluded.model,
            content_hash = excluded.content_hash,
            content_html = excluded.content_html,
            updated_at = excluded.updated_at",
    )
    .bind(params.work_id)
    .bind(params.chapter_idx)
    .bind(params.target_language)
    .bind(params.provider)
    .bind(params.source_language)
    .bind(params.model)
    .bind(params.config_fingerprint)
    .bind(params.scope_account_id)
    .bind(params.content_hash)
    .bind(params.content_html)
    .bind(now)
    .execute(db.library())
    .await?;
    db.bump_write_epoch();
    Ok(())
}
