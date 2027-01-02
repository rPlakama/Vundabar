//! Persistence helpers for the AO3 integration: encrypted-session rows, cached
//! AO3 work lookups (search/detail fallbacks when AO3 is unreachable) and
//! import persistence (`read_works` + `read_chapters` in library.db and
//! `chapter_cache` in media.db so the shared novel reader serves the content).

use std::collections::HashMap;

use sqlx::Row;
use vundabar_ao3::FetchedWork;
use vundabar_types::{Ao3SearchQuery, Ao3WorkCard};

use crate::activity::log_activity;
use crate::db::{Db, now_ms};
use crate::error::{AppError, AppResult};
use crate::read::catalog_queries::{
    normalize_names, replace_work_authors, replace_work_tags, sha256_hex,
};
use crate::read::series_order;
use crate::state::AppState;

const MAX_AO3_TAGS: usize = 80;
const MAX_AO3_TAG_CHARS: usize = 100;
const MAX_AO3_AUTHORS: usize = 20;
const MAX_AO3_AUTHOR_CHARS: usize = 200;

// ---------------------------------------------------------------------------
// Encrypted session rows
// ---------------------------------------------------------------------------

/// One `ao3_sessions` row (ciphertext + nonce only; plaintext never lives here).
#[derive(Debug, Clone)]
pub struct SessionRow {
    pub ciphertext: Vec<u8>,
    pub nonce: Vec<u8>,
    pub key_version: i64,
    pub username: Option<String>,
    pub authenticated: bool,
    pub state: String,
    pub pseuds: Vec<String>,
    pub verified_at: Option<i64>,
    pub source: String,
    pub updated_at: i64,
}

/// Parameters for persisting an AO3 session row.
pub struct UpsertSessionParams<'a> {
    pub account_id: i64,
    pub ciphertext: &'a [u8],
    pub nonce: &'a [u8],
    pub key_version: i64,
    pub username: Option<&'a str>,
    pub authenticated: bool,
    pub state: &'a str,
    pub pseuds: &'a [String],
    pub verified_at: Option<i64>,
    pub source: &'a str,
    pub updated_at: i64,
}

/// Load the encrypted session row for an account.
pub async fn load_session_row(db: &Db, account_id: i64) -> AppResult<Option<SessionRow>> {
    let row = sqlx::query(
        "SELECT ciphertext, nonce, key_version, username, authenticated, state, pseuds_json, verified_at, source, updated_at
         FROM ao3_sessions WHERE account_id = ?1",
    )
    .bind(account_id)
    .fetch_optional(db.library())
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let pseuds_raw: String = row.try_get("pseuds_json")?;
    let pseuds: Vec<String> = serde_json::from_str(&pseuds_raw).unwrap_or_default();
    Ok(Some(SessionRow {
        ciphertext: row.try_get("ciphertext")?,
        nonce: row.try_get("nonce")?,
        key_version: row.try_get("key_version")?,
        username: row.try_get("username")?,
        authenticated: row.try_get::<i64, _>("authenticated")? != 0,
        state: row.try_get("state")?,
        pseuds,
        verified_at: row.try_get("verified_at")?,
        source: row.try_get("source")?,
        updated_at: row.try_get("updated_at")?,
    }))
}

/// Insert or replace the encrypted session row for an account.
pub async fn upsert_session_row(db: &Db, params: &UpsertSessionParams<'_>) -> AppResult<()> {
    let pseuds_json = serde_json::to_string(params.pseuds).unwrap_or_else(|_| "[]".to_owned());
    sqlx::query(
        "INSERT INTO ao3_sessions (
            account_id, ciphertext, nonce, key_version, username, authenticated,
            state, pseuds_json, verified_at, source, updated_at
         )
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT(account_id) DO UPDATE SET
            ciphertext = excluded.ciphertext,
            nonce = excluded.nonce,
            key_version = excluded.key_version,
            username = excluded.username,
            authenticated = excluded.authenticated,
            state = excluded.state,
            pseuds_json = excluded.pseuds_json,
            verified_at = excluded.verified_at,
            source = excluded.source,
            updated_at = excluded.updated_at",
    )
    .bind(params.account_id)
    .bind(params.ciphertext)
    .bind(params.nonce)
    .bind(params.key_version)
    .bind(params.username)
    .bind(i64::from(params.authenticated))
    .bind(params.state)
    .bind(pseuds_json)
    .bind(params.verified_at)
    .bind(params.source)
    .bind(params.updated_at)
    .execute(db.library())
    .await?;
    db.bump_write_epoch();
    Ok(())
}

/// Delete the stored session row for an account.
pub async fn delete_session_row(db: &Db, account_id: i64) -> AppResult<()> {
    sqlx::query("DELETE FROM ao3_sessions WHERE account_id = ?1")
        .bind(account_id)
        .execute(db.library())
        .await?;
    db.bump_write_epoch();
    Ok(())
}

// ---------------------------------------------------------------------------
// Cached-work lookups
// ---------------------------------------------------------------------------

/// Map `external_id` (AO3 numeric id) → local `read_works.id` for the given ids.
pub async fn local_work_ids_for_external(
    db: &Db,
    external_ids: &[String],
) -> AppResult<HashMap<String, i64>> {
    let mut map = HashMap::new();
    if external_ids.is_empty() {
        return Ok(map);
    }
    let placeholders = (1..=external_ids.len())
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT id, external_id FROM read_works WHERE source = 'ao3' AND external_id IN ({placeholders}) ORDER BY id ASC"
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
    for external_id in external_ids {
        query = query.bind(external_id);
    }
    for row in query.fetch_all(db.library()).await? {
        let id: i64 = row.try_get("id")?;
        let external_id: Option<String> = row.try_get("external_id")?;
        if let Some(external_id) = external_id {
            map.entry(external_id).or_insert(id);
        }
    }
    Ok(map)
}

/// Local `read_works.id` for an AO3 work, when imported.
pub async fn local_work_id_for_external(db: &Db, ao3_id: &str) -> AppResult<Option<i64>> {
    let id: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM read_works WHERE source = 'ao3' AND external_id = ?1 ORDER BY id ASC LIMIT 1",
    )
    .bind(ao3_id)
    .fetch_optional(db.library())
    .await?;
    Ok(id)
}

/// Build a remote-shaped card from one cached `read_works` row. The stored
/// `metadata_json` (the original card) is preferred; a row-only fallback keeps
/// cache reads resilient if the JSON was hand-edited.
fn card_from_cached_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<Ao3WorkCard> {
    let id: i64 = row.try_get("id")?;
    let external_id: Option<String> = row.try_get("external_id")?;
    let metadata_json: Option<String> = row.try_get("metadata_json")?;
    if let Some(raw) = metadata_json.as_deref()
        && let Ok(mut card) = serde_json::from_str::<Ao3WorkCard>(raw)
    {
        if card.ao3_id.is_empty() {
            card.ao3_id = external_id.clone().unwrap_or_default();
        }
        card.local_work_id = Some(id);
        return Ok(card);
    }
    let author: Option<String> = row.try_get("author")?;
    let authors: Vec<String> = author
        .as_deref()
        .map(|raw| {
            raw.split(',')
                .map(|part| part.trim().to_owned())
                .filter(|part| !part.is_empty())
                .collect()
        })
        .unwrap_or_default();
    Ok(Ao3WorkCard {
        ao3_id: external_id.unwrap_or_default(),
        title: row.try_get("title")?,
        authors,
        fandoms: Vec::new(),
        tags: Vec::new(),
        summary: row.try_get("overview")?,
        words: row.try_get("word_count")?,
        chapters: row.try_get("chapter_count")?,
        kudos: 0,
        rating: None,
        warnings: Vec::new(),
        category: None,
        updated_at: None,
        local_work_id: Some(id),
    })
}

/// Cached card for one AO3 work (detail fallback).
pub async fn cached_work_card(db: &Db, ao3_id: &str) -> AppResult<Option<Ao3WorkCard>> {
    let row = sqlx::query(
        "SELECT id, external_id, title, author, overview, word_count, chapter_count, metadata_json FROM read_works WHERE source = 'ao3' AND external_id = ?1 ORDER BY id ASC LIMIT 1",
    )
    .bind(ao3_id)
    .fetch_optional(db.library())
    .await?;
    match row {
        Some(row) => Ok(Some(card_from_cached_row(&row)?)),
        None => Ok(None),
    }
}

/// Chapter titles for a cached AO3 work: `read_chapters` first, then
/// `chapter_cache` when the listing index is missing.
pub async fn cached_chapter_titles(db: &Db, work_id: i64) -> AppResult<Vec<String>> {
    let titles: Vec<String> = sqlx::query_scalar(
        "SELECT title FROM read_chapters WHERE work_id = ?1 ORDER BY chapter_idx ASC",
    )
    .bind(work_id)
    .fetch_all(db.library())
    .await?;
    if !titles.is_empty() {
        return Ok(titles);
    }
    let titles: Vec<String> = sqlx::query_scalar(
        "SELECT title FROM chapter_cache WHERE work_id = ?1 ORDER BY chapter_idx ASC",
    )
    .bind(work_id)
    .fetch_all(db.media())
    .await?;
    Ok(titles)
}

/// Cache fallback for AO3 search: filter cached AO3 works by the query's text,
/// fandom, tag, rating and sort hints.
pub async fn cached_search(
    db: &Db,
    query: &Ao3SearchQuery,
    limit: u32,
) -> AppResult<Vec<Ao3WorkCard>> {
    let rows = sqlx::query(
        "SELECT id, external_id, title, author, overview, word_count, chapter_count, metadata_json FROM read_works WHERE source = 'ao3' ORDER BY updated_at DESC, id DESC",
    )
    .fetch_all(db.library())
    .await?;
    let mut cards: Vec<Ao3WorkCard> = Vec::with_capacity(rows.len());
    for row in &rows {
        let card = card_from_cached_row(row)?;
        if cached_matches(&card, query) {
            cards.push(card);
        }
    }
    match query
        .sort
        .as_deref()
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("kudos") => {
            cards.sort_by(|a, b| b.kudos.cmp(&a.kudos).then_with(|| a.title.cmp(&b.title)))
        }
        Some("words") => {
            cards.sort_by(|a, b| b.words.cmp(&a.words).then_with(|| a.title.cmp(&b.title)))
        }
        Some("title") => cards.sort_by_key(|card| card.title.to_lowercase()),
        Some("updated") | Some("revised") => {
            cards.sort_by(|a, b| {
                b.updated_at
                    .cmp(&a.updated_at)
                    .then_with(|| a.title.cmp(&b.title))
            });
        }
        _ => {}
    }
    if query
        .sort_direction
        .as_deref()
        .is_some_and(|d| d.trim().eq_ignore_ascii_case("asc"))
    {
        cards.reverse();
    }
    cards.truncate(limit as usize);
    Ok(cards)
}

fn contains_ci(haystack: &str, needle: &str) -> bool {
    haystack.to_lowercase().contains(&needle.to_lowercase())
}

fn cached_matches(card: &Ao3WorkCard, query: &Ao3SearchQuery) -> bool {
    if let Some(q) = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let hit = card.ao3_id == q
            || contains_ci(&card.title, q)
            || card.authors.iter().any(|author| contains_ci(author, q))
            || card.tags.iter().any(|tag| contains_ci(tag, q))
            || card.fandoms.iter().any(|fandom| contains_ci(fandom, q))
            || card
                .summary
                .as_deref()
                .is_some_and(|summary| contains_ci(summary, q));
        if !hit {
            return false;
        }
    }
    if let Some(fandom) = query
        .fandom
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        && !card
            .fandoms
            .iter()
            .chain(card.tags.iter())
            .any(|value| contains_ci(value, fandom))
    {
        return false;
    }
    if let Some(tag) = query
        .tag
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        for wanted in tag
            .split(',')
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            if !card
                .tags
                .iter()
                .chain(card.fandoms.iter())
                .any(|value| contains_ci(value, wanted))
            {
                return false;
            }
        }
    }
    if let Some(title) = query
        .title
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        && !contains_ci(&card.title, title)
    {
        return false;
    }
    if let Some(creator) = query
        .creator
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        && !card.authors.iter().any(|a| contains_ci(a, creator))
    {
        return false;
    }
    if query.single_chapter.unwrap_or(false) && card.chapters != 1 {
        return false;
    }
    if let Some(expr) = query
        .words
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        && !matches_numeric_expr(card.words, expr)
    {
        return false;
    }
    if let Some(expr) = query
        .kudos
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        && !matches_numeric_expr(card.kudos, expr)
    {
        return false;
    }
    for multi in [&query.characters, &query.relationships] {
        if let Some(raw) = multi
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            for wanted in raw.split(',').map(str::trim).filter(|v| !v.is_empty()) {
                if !card.tags.iter().any(|value| contains_ci(value, wanted)) {
                    return false;
                }
            }
        }
    }
    if let Some(warnings) = query
        .warnings
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        && !warnings
            .split(',')
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .any(|wanted| card.warnings.iter().any(|w| contains_ci(w, wanted)))
    {
        return false;
    }
    if let Some(categories) = query
        .categories
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        && !categories
            .split(',')
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .any(|wanted| {
                card.category
                    .as_deref()
                    .is_some_and(|c| contains_ci(c, wanted))
            })
    {
        return false;
    }
    if let Some(rating) = query
        .rating
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        && !card
            .rating
            .as_deref()
            .is_some_and(|value| contains_ci(value, rating) || rating.eq_ignore_ascii_case(value))
    {
        return false;
    }
    true
}

fn matches_numeric_expr(value: i64, expr: &str) -> bool {
    let s = expr.trim().replace(',', "");
    if let Some(rest) = s.strip_prefix(">=") {
        return rest.trim().parse::<i64>().is_ok_and(|n| value >= n);
    }
    if let Some(rest) = s.strip_prefix("<=") {
        return rest.trim().parse::<i64>().is_ok_and(|n| value <= n);
    }
    if let Some(rest) = s.strip_prefix('>') {
        return rest.trim().parse::<i64>().is_ok_and(|n| value > n);
    }
    if let Some(rest) = s.strip_prefix('<') {
        return rest.trim().parse::<i64>().is_ok_and(|n| value < n);
    }
    if let Some((a, b)) = s.split_once('-') {
        let lo = a.trim().parse::<i64>().ok();
        let hi = b.trim().parse::<i64>().ok();
        return match (lo, hi) {
            (Some(lo), Some(hi)) => value >= lo && value <= hi,
            (Some(lo), None) => value >= lo,
            (None, Some(hi)) => value <= hi,
            (None, None) => true,
        };
    }
    s.parse::<i64>().map_or(true, |n| value == n)
}

// ---------------------------------------------------------------------------
// Import persistence
// ---------------------------------------------------------------------------

/// Result of persisting one AO3 work import.
#[derive(Debug, Clone)]
pub struct ImportOutcome {
    pub local_work_id: i64,
    pub title: String,
    pub chapter_count: i64,
}

/// Persist a fetched AO3 work + chapters into `read_works`/`read_chapters`
/// (library.db) and `chapter_cache` (media.db), deduplicating by `external_id`
/// (a re-import updates the existing row and replaces chapters/content).
pub async fn persist_import(
    state: &AppState,
    actor_account_id: i64,
    ao3_id: &str,
    fetched: &FetchedWork,
) -> AppResult<ImportOutcome> {
    let db = &state.db;
    if fetched.chapters.is_empty() {
        return Err(AppError::new(
            vundabar_types::ErrorCode::UpstreamError,
            "AO3 work had no chapters to import",
        ));
    }
    let title = fetched.work.title.trim();
    if title.is_empty() {
        return Err(AppError::new(
            vundabar_types::ErrorCode::UpstreamError,
            "AO3 work title was empty",
        ));
    }
    let now = now_ms();
    let card = &fetched.work;
    let authors = normalize_names(&card.authors, MAX_AO3_AUTHORS, MAX_AO3_AUTHOR_CHARS);
    let author_string = if authors.is_empty() {
        None
    } else {
        Some(authors.join(", "))
    };
    let mut tag_pool: Vec<String> = Vec::new();
    tag_pool.extend(card.fandoms.iter().cloned());
    tag_pool.extend(card.tags.iter().cloned());
    tag_pool.extend(card.warnings.iter().cloned());
    if let Some(rating) = &card.rating {
        tag_pool.push(rating.clone());
    }
    if let Some(category) = &card.category {
        tag_pool.push(category.clone());
    }
    let tags = normalize_names(&tag_pool, MAX_AO3_TAGS, MAX_AO3_TAG_CHARS);
    let sort_title = series_order::natural_key(title);
    let chapter_count = i64::try_from(fetched.chapters.len()).unwrap_or(i64::MAX);
    let mut word_count = card.words;
    if word_count <= 0 {
        word_count = fetched
            .chapters
            .iter()
            .fold(0_i64, |sum, chapter| sum.saturating_add(chapter.word_count));
    }
    let overview = card
        .summary
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let metadata_json = serde_json::to_string(card)
        .map_err(|_| AppError::internal("failed to serialize AO3 card"))?;

    // library.db: work row + chapter listing index + taxonomy links.
    let mut tx = db.library().begin().await?;
    let existing: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM read_works WHERE source = 'ao3' AND external_id = ?1 ORDER BY id ASC LIMIT 1",
    )
    .bind(ao3_id)
    .fetch_optional(&mut *tx)
    .await?;
    let work_id = match existing {
        Some(id) => {
            sqlx::query(
                "UPDATE read_works SET title = ?1, sort_title = ?2, author = ?3, overview = ?4, language = ?5, page_count = 0, chapter_count = ?6, word_count = ?7, metadata_json = ?8, updated_at = ?9 WHERE id = ?10",
            )
            .bind(title)
            .bind(&sort_title)
            .bind(&author_string)
            .bind(overview)
            .bind(&fetched.language)
            .bind(chapter_count)
            .bind(word_count)
            .bind(&metadata_json)
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await?;
            id
        }
        None => {
            let result = sqlx::query(
                "INSERT INTO read_works (library_id, series_id, kind, format, title, sort_title, author, year, overview, language, page_count, chapter_count, word_count, palette_seed, cover_rel, fs_path, fs_size, fs_mtime_ns, source, external_id, metadata_json, added_at, updated_at)
                 VALUES (NULL, NULL, 'ao3', 'ao3', ?1, ?2, ?3, NULL, ?4, ?5, 0, ?6, ?7, NULL, NULL, NULL, 0, 0, 'ao3', ?8, ?9, ?10, ?10)",
            )
            .bind(title)
            .bind(&sort_title)
            .bind(&author_string)
            .bind(overview)
            .bind(&fetched.language)
            .bind(chapter_count)
            .bind(word_count)
            .bind(ao3_id)
            .bind(&metadata_json)
            .bind(now)
            .execute(&mut *tx)
            .await?;
            result.last_insert_rowid()
        }
    };
    sqlx::query("DELETE FROM read_chapters WHERE work_id = ?1")
        .bind(work_id)
        .execute(&mut *tx)
        .await?;
    for chapter in &fetched.chapters {
        sqlx::query(
            "INSERT INTO read_chapters (work_id, chapter_idx, title, word_count) VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(work_id)
        .bind(chapter.index)
        .bind(&chapter.title)
        .bind(chapter.word_count)
        .execute(&mut *tx)
        .await?;
    }
    replace_work_authors(&mut tx, work_id, &authors).await?;
    replace_work_tags(&mut tx, work_id, &tags).await?;
    tx.commit().await?;

    // media.db: sanitized chapter content for the shared novel reader.
    let mut media_tx = db.media().begin().await?;
    sqlx::query("DELETE FROM chapter_cache WHERE work_id = ?1")
        .bind(work_id)
        .execute(&mut *media_tx)
        .await?;
    for chapter in &fetched.chapters {
        let content_hash = sha256_hex(chapter.html.as_bytes());
        sqlx::query(
            "INSERT INTO chapter_cache (work_id, chapter_idx, title, content_html, content_hash, word_count, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)
             ON CONFLICT(work_id, chapter_idx) DO UPDATE SET
                title = excluded.title,
                content_html = excluded.content_html,
                content_hash = excluded.content_hash,
                word_count = excluded.word_count,
                updated_at = excluded.updated_at",
        )
        .bind(work_id)
        .bind(chapter.index)
        .bind(&chapter.title)
        .bind(&chapter.html)
        .bind(&content_hash)
        .bind(chapter.word_count)
        .bind(now)
        .execute(&mut *media_tx)
        .await?;
    }
    media_tx.commit().await?;
    db.bump_write_epoch();

    if let Err(err) = log_activity(
        db,
        "ao3.import",
        "info",
        &format!("imported AO3 work {ao3_id} ({chapter_count} chapters)"),
        Some(actor_account_id),
        None,
    )
    .await
    {
        tracing::warn!(error = %err, "activity log write failed");
    }

    Ok(ImportOutcome {
        local_work_id: work_id,
        title: title.to_owned(),
        chapter_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(tags: &[&str]) -> Ao3WorkCard {
        Ao3WorkCard {
            ao3_id: "1".to_owned(),
            title: "Test work".to_owned(),
            authors: Vec::new(),
            fandoms: vec!["Original Work".to_owned()],
            tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
            summary: None,
            words: 0,
            chapters: 0,
            kudos: 0,
            rating: None,
            warnings: Vec::new(),
            category: None,
            updated_at: None,
            local_work_id: None,
        }
    }

    #[test]
    fn cached_search_matches_all_comma_separated_tags() {
        let card = card(&["Fluff", "Slow Burn"]);
        let query = |tag: &str| Ao3SearchQuery {
            tag: Some(tag.to_owned()),
            ..Default::default()
        };
        assert!(cached_matches(&card, &query("Fluff, Slow Burn")));
        assert!(cached_matches(&card, &query("fluff")));
        assert!(cached_matches(&card, &query("Fluff, ")));
        assert!(!cached_matches(&card, &query("Fluff, Angst")));
    }
}
