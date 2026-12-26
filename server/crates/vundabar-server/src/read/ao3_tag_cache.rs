//! Persistent local AO3 tag cache backed by `media.db` (`ao3_known_tags` +
//! `ao3_tag_query_cache`).
//!
//! * Every autocomplete response, live tag search, tag-works browse, search
//!   result page, work detail and import harvests public tags into
//!   `ao3_known_tags` inside a single SQLite transaction (zero N+1 queries).
//! * Local autocomplete & tag browsing query `ao3_known_tags` directly (zero
//!   upstream AO3 requests).
//! * `ao3_tag_query_cache` caches upstream autocomplete, tag-search, and
//!   tag-works payloads with bounded TTLs so repeated lookups or clicks do not
//!   re-fetch AO3.

use std::collections::{BTreeMap, HashSet};

use serde::Serialize;
use serde::de::DeserializeOwned;
use sqlx::Row;
use vundabar_ao3::normalize_tag_kind;
use vundabar_types::{Ao3KnownTagsResponse, Ao3TagEntry, Ao3WorkCard};

use crate::db::{Db, now_ms};
use crate::error::AppResult;

/// TTL for upstream autocomplete / tag-search query cache entries (30 min).
pub const AUTOCOMPLETE_CACHE_TTL_MS: i64 = 30 * 60 * 1000;
/// TTL for upstream tag-works browse pages (10 min).
pub const TAG_WORKS_CACHE_TTL_MS: i64 = 10 * 60 * 1000;

const MAX_TAG_NAME_CHARS: usize = 150;
const MAX_HARVEST_BATCH: usize = 500;

struct CleanTag<'a> {
    kind: &'a str,
    lower: String,
    name: String,
    canonical: i64,
    canonical_name: Option<&'a str>,
    work_count: Option<i64>,
    source: &'a str,
}

/// Upsert a batch of public AO3 tags into `media.db:ao3_known_tags` inside one
/// transaction. Empty/overlong names are skipped.
pub async fn upsert_known_tags(db: &Db, tags: &[Ao3TagEntry]) -> AppResult<usize> {
    if tags.is_empty() {
        return Ok(0);
    }
    let now = now_ms();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut cleaned: Vec<CleanTag<'_>> = Vec::with_capacity(tags.len().min(MAX_HARVEST_BATCH));
    for tag in tags {
        if cleaned.len() >= MAX_HARVEST_BATCH {
            break;
        }
        let name = tag.name.trim();
        if name.is_empty() || name.chars().count() > MAX_TAG_NAME_CHARS {
            continue;
        }
        let kind = normalize_tag_kind(&tag.kind).unwrap_or("tag");
        let lower = name.to_lowercase();
        if !seen.insert((kind.to_owned(), lower.clone())) {
            continue;
        }
        let canonical = i64::from(tag.canonical);
        let canonical_name = tag
            .canonical_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let source = if tag.source.trim().is_empty() {
            "observed"
        } else {
            tag.source.trim()
        };
        cleaned.push(CleanTag {
            kind,
            lower,
            name: name.to_owned(),
            canonical,
            canonical_name,
            work_count: tag.work_count,
            source,
        });
    }
    if cleaned.is_empty() {
        return Ok(0);
    }

    let mut tx = db.media().begin().await?;
    for tag in &cleaned {
        sqlx::query(
            "INSERT INTO ao3_known_tags (
                kind, name_lower, name, canonical, canonical_name, work_count,
                use_count, source, first_seen_at, last_seen_at
             )
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, ?7, ?8, ?8)
             ON CONFLICT(kind, name_lower) DO UPDATE SET
                name = CASE
                    WHEN excluded.canonical > ao3_known_tags.canonical THEN excluded.name
                    ELSE ao3_known_tags.name
                END,
                canonical = MAX(ao3_known_tags.canonical, excluded.canonical),
                canonical_name = COALESCE(excluded.canonical_name, ao3_known_tags.canonical_name),
                work_count = COALESCE(excluded.work_count, ao3_known_tags.work_count),
                use_count = ao3_known_tags.use_count + 1,
                source = CASE
                    WHEN excluded.source IN ('autocomplete', 'tag_search') THEN excluded.source
                    ELSE ao3_known_tags.source
                END,
                last_seen_at = excluded.last_seen_at",
        )
        .bind(tag.kind)
        .bind(&tag.lower)
        .bind(&tag.name)
        .bind(tag.canonical)
        .bind(tag.canonical_name)
        .bind(tag.work_count)
        .bind(tag.source)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    db.bump_write_epoch();
    Ok(cleaned.len())
}

/// Harvest all fandoms and tags from a slice of AO3 work cards into the local
/// `ao3_known_tags` cache. Failures are logged by callers and never block the
/// primary user request.
pub async fn harvest_work_cards(db: &Db, cards: &[Ao3WorkCard], source: &str) -> AppResult<usize> {
    let mut entries: Vec<Ao3TagEntry> = Vec::new();
    for card in cards {
        for fandom in &card.fandoms {
            entries.push(Ao3TagEntry {
                name: fandom.clone(),
                kind: "fandom".to_owned(),
                canonical: false,
                canonical_name: None,
                work_count: None,
                use_count: 1,
                source: source.to_owned(),
            });
        }
        for tag in &card.tags {
            entries.push(Ao3TagEntry {
                name: tag.clone(),
                kind: "freeform".to_owned(),
                canonical: false,
                canonical_name: None,
                work_count: None,
                use_count: 1,
                source: source.to_owned(),
            });
        }
    }
    upsert_known_tags(db, &entries).await
}

/// Query locally stored `ao3_known_tags` with optional substring/FTS search and
/// kind filter, plus per-kind aggregate counts.
pub async fn query_known_tags(
    db: &Db,
    query: Option<&str>,
    kind: Option<&str>,
    limit: u32,
) -> AppResult<Ao3KnownTagsResponse> {
    let counts = load_kind_counts(db).await?;
    let trimmed = query.map(str::trim).unwrap_or("");
    let norm_kind = kind
        .map(str::trim)
        .filter(|s| {
            !s.is_empty() && !s.eq_ignore_ascii_case("all") && !s.eq_ignore_ascii_case("tag")
        })
        .and_then(normalize_tag_kind);
    let capped = i64::from(limit.clamp(1, 200));

    let rows = if trimmed.is_empty() {
        match norm_kind {
            Some(k) => {
                sqlx::query(
                    "SELECT name, kind, canonical, canonical_name, work_count, use_count, source
                     FROM ao3_known_tags
                     WHERE kind = ?1
                     ORDER BY canonical DESC, COALESCE(work_count, 0) DESC, use_count DESC, name_lower ASC
                     LIMIT ?2",
                )
                .bind(k)
                .bind(capped)
                .fetch_all(db.media())
                .await?
            }
            None => {
                sqlx::query(
                    "SELECT name, kind, canonical, canonical_name, work_count, use_count, source
                     FROM ao3_known_tags
                     WHERE kind != 'pseud'
                     ORDER BY canonical DESC, COALESCE(work_count, 0) DESC, use_count DESC, name_lower ASC
                     LIMIT ?1",
                )
                .bind(capped)
                .fetch_all(db.media())
                .await?
            }
        }
    } else {
        let lower = trimmed.to_lowercase();
        let prefix = format!("{lower}%");
        let contains = format!("%{lower}%");
        let fts_match = build_fts_prefix_query(trimmed);
        search_known_rows(
            db,
            norm_kind,
            &lower,
            &prefix,
            &contains,
            fts_match.as_deref(),
            capped,
        )
        .await?
    };

    let tags = rows_to_entries(&rows)?;
    let total = if trimmed.is_empty() {
        match norm_kind {
            Some(k) => counts.get(k).copied().unwrap_or(0),
            None => counts
                .iter()
                .filter(|(k, _)| k.as_str() != "pseud")
                .map(|(_, v)| *v)
                .sum(),
        }
    } else {
        i64::try_from(tags.len()).unwrap_or(i64::MAX)
    };

    Ok(Ao3KnownTagsResponse {
        tags,
        total,
        counts,
    })
}

/// Fast local autocomplete lookup against `ao3_known_tags` (deduplicated by
/// lowercase name when `kind == "tag"` spans multiple kinds).
pub async fn local_autocomplete(
    db: &Db,
    kind: &str,
    term: &str,
    limit: u32,
) -> AppResult<Vec<Ao3TagEntry>> {
    let trimmed = term.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let norm_kind = normalize_tag_kind(kind).unwrap_or("tag");
    let kind_filter = if norm_kind == "tag" {
        None
    } else {
        Some(norm_kind)
    };
    let lower = trimmed.to_lowercase();
    let prefix = format!("{lower}%");
    let contains = format!("%{lower}%");
    let fts_match = build_fts_prefix_query(trimmed);
    let capped = i64::from(limit.clamp(1, 50));
    let rows = search_known_rows(
        db,
        kind_filter,
        &lower,
        &prefix,
        &contains,
        fts_match.as_deref(),
        capped,
    )
    .await?;
    let all = rows_to_entries(&rows)?;
    let mut seen = HashSet::new();
    let mut deduped = Vec::with_capacity(all.len());
    for entry in all {
        if seen.insert(entry.name.to_lowercase()) {
            deduped.push(entry);
        }
    }
    Ok(deduped)
}

async fn search_known_rows(
    db: &Db,
    kind_filter: Option<&str>,
    lower: &str,
    prefix: &str,
    contains: &str,
    fts_match: Option<&str>,
    limit: i64,
) -> AppResult<Vec<sqlx::sqlite::SqliteRow>> {
    // Prefer FTS5 index when the query has valid unicode tokens, and fall back
    // to substring `LIKE` if FTS returns nothing (e.g. mid-word or punctuation
    // queries like `a/b` or `burn`).
    if let Some(fts) = fts_match {
        let fts_rows = match kind_filter {
            Some(k) => {
                sqlx::query(
                    "SELECT t.name, t.kind, t.canonical, t.canonical_name, t.work_count, t.use_count, t.source
                     FROM ao3_known_tags t
                     JOIN ao3_known_tags_fts f ON f.rowid = t.id
                     WHERE t.kind = ?1 AND ao3_known_tags_fts MATCH ?2
                     ORDER BY
                        CASE WHEN t.name_lower = ?3 THEN 0 WHEN t.name_lower LIKE ?4 THEN 1 ELSE 2 END,
                        t.canonical DESC,
                        COALESCE(t.work_count, 0) DESC,
                        t.use_count DESC,
                        t.name_lower ASC
                     LIMIT ?5",
                )
                .bind(k)
                .bind(fts)
                .bind(lower)
                .bind(prefix)
                .bind(limit)
                .fetch_all(db.media())
                .await
            }
            None => {
                sqlx::query(
                    "SELECT t.name, t.kind, t.canonical, t.canonical_name, t.work_count, t.use_count, t.source
                     FROM ao3_known_tags t
                     JOIN ao3_known_tags_fts f ON f.rowid = t.id
                     WHERE t.kind != 'pseud' AND ao3_known_tags_fts MATCH ?1
                     ORDER BY
                        CASE WHEN t.name_lower = ?2 THEN 0 WHEN t.name_lower LIKE ?3 THEN 1 ELSE 2 END,
                        t.canonical DESC,
                        COALESCE(t.work_count, 0) DESC,
                        t.use_count DESC,
                        t.name_lower ASC
                     LIMIT ?4",
                )
                .bind(fts)
                .bind(lower)
                .bind(prefix)
                .bind(limit)
                .fetch_all(db.media())
                .await
            }
        };
        if let Ok(rows) = fts_rows
            && !rows.is_empty()
        {
            return Ok(rows);
        }
    }

    let rows = match kind_filter {
        Some(k) => {
            sqlx::query(
                "SELECT name, kind, canonical, canonical_name, work_count, use_count, source
                 FROM ao3_known_tags
                 WHERE kind = ?1 AND name_lower LIKE ?2
                 ORDER BY
                    CASE WHEN name_lower = ?3 THEN 0 WHEN name_lower LIKE ?4 THEN 1 ELSE 2 END,
                    canonical DESC,
                    COALESCE(work_count, 0) DESC,
                    use_count DESC,
                    name_lower ASC
                 LIMIT ?5",
            )
            .bind(k)
            .bind(contains)
            .bind(lower)
            .bind(prefix)
            .bind(limit)
            .fetch_all(db.media())
            .await?
        }
        None => {
            sqlx::query(
                "SELECT name, kind, canonical, canonical_name, work_count, use_count, source
                 FROM ao3_known_tags
                 WHERE kind != 'pseud' AND name_lower LIKE ?1
                 ORDER BY
                    CASE WHEN name_lower = ?2 THEN 0 WHEN name_lower LIKE ?3 THEN 1 ELSE 2 END,
                    canonical DESC,
                    COALESCE(work_count, 0) DESC,
                    use_count DESC,
                    name_lower ASC
                 LIMIT ?4",
            )
            .bind(contains)
            .bind(lower)
            .bind(prefix)
            .bind(limit)
            .fetch_all(db.media())
            .await?
        }
    };
    Ok(rows)
}

async fn load_kind_counts(db: &Db) -> AppResult<BTreeMap<String, i64>> {
    let rows = sqlx::query("SELECT kind, COUNT(*) AS cnt FROM ao3_known_tags GROUP BY kind")
        .fetch_all(db.media())
        .await?;
    let mut map = BTreeMap::new();
    for row in rows {
        let kind: String = row.try_get("kind")?;
        let count: i64 = row.try_get("cnt")?;
        map.insert(kind, count);
    }
    Ok(map)
}

fn rows_to_entries(rows: &[sqlx::sqlite::SqliteRow]) -> AppResult<Vec<Ao3TagEntry>> {
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(Ao3TagEntry {
            name: row.try_get("name")?,
            kind: row.try_get("kind")?,
            canonical: row.try_get::<i64, _>("canonical")? != 0,
            canonical_name: row.try_get("canonical_name")?,
            work_count: row.try_get("work_count")?,
            use_count: row.try_get("use_count")?,
            source: row.try_get("source")?,
        });
    }
    Ok(out)
}

/// Sanitize a free-text query into a safe FTS5 prefix expression
/// (`"tok1"* "tok2"*`). Returns `None` if no alphanumeric tokens exist.
fn build_fts_prefix_query(raw: &str) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for token in raw.split(|c: char| !c.is_alphanumeric()) {
        if token.is_empty() {
            continue;
        }
        parts.push(format!("\"{token}\"*"));
        if parts.len() >= 8 {
            break;
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" "))
    }
}

// ---------------------------------------------------------------------------
// Short-TTL upstream query cache (`ao3_tag_query_cache`)
// ---------------------------------------------------------------------------

/// Read a non-expired cached JSON payload from `ao3_tag_query_cache`.
pub async fn get_cached_query<T: DeserializeOwned>(
    db: &Db,
    cache_key: &str,
) -> AppResult<Option<T>> {
    let now = now_ms();
    let payload: Option<String> = sqlx::query_scalar(
        "SELECT payload_json FROM ao3_tag_query_cache WHERE cache_key = ?1 AND expires_at > ?2",
    )
    .bind(cache_key)
    .bind(now)
    .fetch_optional(db.media())
    .await?;
    let Some(raw) = payload else {
        return Ok(None);
    };
    Ok(serde_json::from_str(&raw).ok())
}

/// Write a cached JSON payload into `ao3_tag_query_cache` and lazily evict
/// expired entries.
pub async fn put_cached_query<T: Serialize>(
    db: &Db,
    cache_key: &str,
    value: &T,
    ttl_ms: i64,
) -> AppResult<()> {
    let Ok(payload) = serde_json::to_string(value) else {
        return Ok(());
    };
    let now = now_ms();
    let expires_at = now.saturating_add(ttl_ms.max(1_000));
    sqlx::query(
        "INSERT INTO ao3_tag_query_cache (cache_key, payload_json, fetched_at, expires_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(cache_key) DO UPDATE SET
            payload_json = excluded.payload_json,
            fetched_at = excluded.fetched_at,
            expires_at = excluded.expires_at",
    )
    .bind(cache_key)
    .bind(payload)
    .bind(now)
    .bind(expires_at)
    .execute(db.media())
    .await?;
    // Best-effort prune of expired rows so the cache stays bounded.
    let _ = sqlx::query("DELETE FROM ao3_tag_query_cache WHERE expires_at <= ?1")
        .bind(now)
        .execute(db.media())
        .await;
    db.bump_write_epoch();
    Ok(())
}
