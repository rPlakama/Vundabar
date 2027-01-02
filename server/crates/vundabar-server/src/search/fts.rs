//! SQLite FTS5 fallback search used when the in-memory `nucleo` index is over
//! its memory budget (or would be). Uses `watch_items_fts` / `read_works_fts`
//! with a sanitized `MATCH` expression (every free-text token is quoted and
//! ANDed), combined with `@tag` / `!@tag` SQL `EXISTS` filters and the
//! resolved `LibraryScope` (ACL ∩ `@<Library>` / `!@<Library>` / Read `@AO3`).
//! If the FTS query itself fails (e.g. a
//! corrupt/missing FTS table or unexpected syntax error) the same token
//! filters are retried as `LIKE` predicates on title/author/overview.
//!
//! Space rules mirror the `nucleo` index:
//! * Watch: films + episodes (an episode also matches when its series title /
//!   overview matches), plus series as separate `kind = "series"` hits.
//! * Read: works (including AO3-cached works with `library_id IS NULL`, which
//!   are visible to every `read:read` caller), plus read series hits.
//! * Series have no tag rows, so `@tag` includes exclude series hits; `!@tag`
//!   filters only tagged item/work entries.
//! * Poster/cover URLs are emitted only after one batched
//!   `media.db:artwork_cache` check.
//!
//! Relevance buckets (FTS ranking is token matching, not fuzzy scoring):
//! direct item/work match `1.0`, episode matched via series title `0.8`,
//! series hit `0.6`; tag-only browsing `1.0`; tie-break by `sort_title` then id.

use std::collections::HashMap;

use sqlx::Row;
use vundabar_types::{MediaSpace, ParsedQuery, SearchHit};

use crate::db::Db;
use crate::error::AppResult;
use crate::http::pagination::like_pattern;

use super::query::text_tokens;
use super::sql::SqlBuilder;
use super::{AO3_LIBRARY_NAME, LibraryScope, nucleo_index};

pub(super) const TEXT_MATCH_SCORE: f32 = 1.0;
const SERIES_TITLE_MATCH_SCORE: f32 = 0.8;
const CROSS_FIELD_SCORE: f32 = 0.7;
const SERIES_HIT_SCORE: f32 = 0.6;
pub(super) const TAG_ONLY_SCORE: f32 = 1.0;
/// LIKE fallback fetches a wider row window so relevance re-ordering in Rust
/// has enough candidates to rank.
const LIKE_FETCH_FACTOR: usize = 4;
const LIKE_FETCH_MAX: usize = 200;

const WATCH_TAGS: TagTables = TagTables {
    links: "watch_item_tags",
    entry_column: "item_id",
};
const READ_TAGS: TagTables = TagTables {
    links: "read_work_tags",
    entry_column: "work_id",
};

/// Link table + entry column for the tag `EXISTS` predicates.
pub(super) struct TagTables {
    pub(super) links: &'static str,
    pub(super) entry_column: &'static str,
}

/// Tag ids resolved per parsed tag (Unicode-aware lowercase match against the
/// `watch_tags` / `read_tags` rows). An empty id list means the tag does not
/// exist in this space: `@tag` then matches nothing and `!@tag` excludes
/// nothing.
pub(super) struct ResolvedTags {
    pub(super) include: Vec<Vec<i64>>,
    pub(super) exclude: Vec<Vec<i64>>,
}

async fn resolve_tags(
    db: &Db,
    space: MediaSpace,
    parsed: &ParsedQuery,
) -> Result<ResolvedTags, sqlx::Error> {
    let mut resolved = ResolvedTags {
        include: Vec::with_capacity(parsed.include_tags.len()),
        exclude: Vec::with_capacity(parsed.exclude_tags.len()),
    };
    if parsed.include_tags.is_empty() && parsed.exclude_tags.is_empty() {
        return Ok(resolved);
    }
    let sql = match space {
        MediaSpace::Watch => "SELECT id, name FROM watch_tags",
        MediaSpace::Read => "SELECT id, name FROM read_tags",
        MediaSpace::Listen => "SELECT id, name FROM listen_tags",
    };
    let rows = sqlx::query(sql).fetch_all(db.library()).await?;
    let mut by_name: HashMap<String, Vec<i64>> = HashMap::new();
    for row in rows {
        let id: i64 = row.try_get("id")?;
        let name: String = row.try_get("name")?;
        by_name
            .entry(name.trim().to_lowercase())
            .or_default()
            .push(id);
    }
    for tag in &parsed.include_tags {
        resolved
            .include
            .push(by_name.get(tag).cloned().unwrap_or_default());
    }
    for tag in &parsed.exclude_tags {
        resolved
            .exclude
            .push(by_name.get(tag).cloned().unwrap_or_default());
    }
    Ok(resolved)
}

/// How the text portion of a query is matched against a catalog table.
enum TextMode<'a> {
    /// FTS5 `MATCH` (primary fallback path).
    Fts(&'a [String]),
    /// `LIKE` token predicates (retry when the FTS query errors).
    Like(&'a [String]),
    /// Tag-only browsing: no text predicate.
    TagOnly,
}

/// Raw ranked row before artwork resolution and DTO conversion.
struct FtsHit {
    entry_id: i64,
    kind: String,
    title: String,
    sort_key: String,
    subtitle: Option<String>,
    year: Option<i32>,
    overview: Option<String>,
    palette_seed: Option<u32>,
    library_id: i64,
    library_name: String,
    route: String,
    series_id: Option<i64>,
    score: f32,
    direct_match: bool,
}

/// Run the FTS5 fallback search for `space`.
pub(crate) async fn search_fts(
    db: &Db,
    space: MediaSpace,
    parsed: &ParsedQuery,
    scope: &LibraryScope,
    limit: usize,
) -> AppResult<Vec<SearchHit>> {
    let limit = limit.clamp(1, 50);
    let tokens = text_tokens(&parsed.text);
    let has_text = !tokens.is_empty();
    let has_include = !parsed.include_tags.is_empty() || scope.filtered;
    if !has_text && !has_include {
        return Ok(Vec::new());
    }
    let tags = resolve_tags(db, space, parsed).await?;
    match space {
        MediaSpace::Watch => search_watch(db, parsed, &tokens, scope, &tags, limit).await,
        MediaSpace::Read => search_read(db, parsed, &tokens, scope, &tags, limit).await,
        MediaSpace::Listen => {
            super::listen_fts::search_listen(db, parsed, &tokens, scope, &tags, limit).await
        }
    }
}

async fn search_watch(
    db: &Db,
    parsed: &ParsedQuery,
    tokens: &[String],
    scope: &LibraryScope,
    tags: &ResolvedTags,
    limit: usize,
) -> AppResult<Vec<SearchHit>> {
    let allowed = &scope.ids;
    if allowed.is_empty() {
        return Ok(Vec::new());
    }
    let has_text = !tokens.is_empty();
    let has_tag_include = !parsed.include_tags.is_empty();
    let mut hits: Vec<FtsHit> = Vec::new();
    if has_text {
        match fetch_watch_items(db, allowed, tags, TextMode::Fts(tokens), limit).await {
            Ok(mut rows) => {
                for row in &mut rows {
                    row.score = if row.direct_match {
                        TEXT_MATCH_SCORE
                    } else {
                        SERIES_TITLE_MATCH_SCORE
                    };
                }
                hits.extend(rows);
            }
            Err(err) if is_fts_query_error(&err) => {
                let fetch_limit = like_fetch_limit(limit);
                let mut rows =
                    fetch_watch_items(db, allowed, tags, TextMode::Like(tokens), fetch_limit)
                        .await?;
                for row in &mut rows {
                    row.score = like_score(tokens, &row.title, row.subtitle.as_deref());
                }
                hits.extend(rows);
            }
            Err(err) => return Err(err.into()),
        }
        if !has_tag_include {
            // Series have no tag rows; they only take part in queries without `@tag` includes.
            let mut series = fetch_watch_series_like(db, allowed, tokens, limit).await?;
            for row in &mut series {
                row.score = SERIES_HIT_SCORE;
            }
            hits.extend(series);
        }
    } else if has_tag_include || scope.filtered {
        let mut rows = fetch_watch_items(db, allowed, tags, TextMode::TagOnly, limit).await?;
        for row in &mut rows {
            row.score = TAG_ONLY_SCORE;
        }
        hits.extend(rows);
        if scope.filtered && !has_tag_include {
            let mut series = fetch_watch_series_like(db, allowed, &[], limit).await?;
            for row in &mut series {
                row.score = TAG_ONLY_SCORE;
            }
            hits.extend(series);
        }
        // Merge items+series in `sort_title`/id order to match the nucleo browse order.
        hits.sort_by(|a, b| (&a.sort_key, a.entry_id).cmp(&(&b.sort_key, b.entry_id)));
    }
    finish_hits(db, MediaSpace::Watch, parsed, hits, limit).await
}

async fn search_read(
    db: &Db,
    parsed: &ParsedQuery,
    tokens: &[String],
    scope: &LibraryScope,
    tags: &ResolvedTags,
    limit: usize,
) -> AppResult<Vec<SearchHit>> {
    let has_text = !tokens.is_empty();
    let has_tag_include = !parsed.include_tags.is_empty();
    let mut hits: Vec<FtsHit> = Vec::new();
    if has_text {
        match fetch_read_works(db, scope, tags, TextMode::Fts(tokens), limit).await {
            Ok(mut rows) => {
                for row in &mut rows {
                    row.score = TEXT_MATCH_SCORE;
                }
                hits.extend(rows);
            }
            Err(err) if is_fts_query_error(&err) => {
                let fetch_limit = like_fetch_limit(limit);
                let mut rows =
                    fetch_read_works(db, scope, tags, TextMode::Like(tokens), fetch_limit).await?;
                for row in &mut rows {
                    row.score = like_score(tokens, &row.title, row.subtitle.as_deref());
                }
                hits.extend(rows);
            }
            Err(err) => return Err(err.into()),
        }
        if !has_tag_include && !scope.ids.is_empty() {
            let mut series = fetch_read_series_like(db, &scope.ids, tokens, limit).await?;
            for row in &mut series {
                row.score = SERIES_HIT_SCORE;
            }
            hits.extend(series);
        }
    } else if has_tag_include || scope.filtered {
        let mut rows = fetch_read_works(db, scope, tags, TextMode::TagOnly, limit).await?;
        for row in &mut rows {
            row.score = TAG_ONLY_SCORE;
        }
        hits.extend(rows);
        if scope.filtered && !has_tag_include && !scope.ids.is_empty() {
            let mut series = fetch_read_series_like(db, &scope.ids, &[], limit).await?;
            for row in &mut series {
                row.score = TAG_ONLY_SCORE;
            }
            hits.extend(series);
        }
        // Merge works+series in `sort_title`/id order to match the nucleo browse order.
        hits.sort_by(|a, b| (&a.sort_key, a.entry_id).cmp(&(&b.sort_key, b.entry_id)));
    }
    finish_hits(db, MediaSpace::Read, parsed, hits, limit).await
}

pub(super) fn like_fetch_limit(limit: usize) -> usize {
    limit
        .saturating_mul(LIKE_FETCH_FACTOR)
        .clamp(1, LIKE_FETCH_MAX)
}

pub(super) fn limit_i64(limit: usize) -> i64 {
    i64::try_from(limit).unwrap_or(i64::MAX)
}

/// Sort merged candidates by relevance then title/id, truncate and resolve
/// artwork in one batched query for the final hits.
async fn finish_hits(
    db: &Db,
    space: MediaSpace,
    parsed: &ParsedQuery,
    mut hits: Vec<FtsHit>,
    limit: usize,
) -> AppResult<Vec<SearchHit>> {
    if hits.is_empty() {
        return Ok(Vec::new());
    }
    // Stable sort: within a relevance bucket the SQL order wins for text rows
    // (bm25 for FTS, sort_title/id for LIKE); tag-only browse rows are pre-sorted.
    hits.sort_by(|a, b| b.score.total_cmp(&a.score));
    hits.truncate(limit);
    let artwork = nucleo_index::load_artwork_sets(db, space).await?;
    let matched_tags = parsed.include_tags.as_slice();
    Ok(hits
        .into_iter()
        .map(|hit| {
            let poster_url = match space {
                MediaSpace::Watch => {
                    nucleo_index::watch_poster_url(&hit.kind, hit.entry_id, hit.series_id, &artwork)
                }
                MediaSpace::Read => {
                    nucleo_index::read_poster_url(&hit.kind, hit.entry_id, &artwork)
                }
                MediaSpace::Listen => None,
            };
            SearchHit {
                space,
                entry_id: hit.entry_id,
                kind: hit.kind,
                title: hit.title,
                subtitle: hit.subtitle,
                year: hit.year,
                overview: hit.overview,
                poster_url,
                palette_seed: hit.palette_seed,
                library_id: hit.library_id,
                library_name: hit.library_name,
                route: hit.route,
                score: hit.score,
                matched_tags: matched_tags.to_vec(),
            }
        })
        .collect())
}

// ---------------------------------------------------------------------------
// Watch queries
// ---------------------------------------------------------------------------

const WATCH_ITEM_COLUMNS: &str = "i.id, i.library_id, i.kind, i.title, i.sort_title, i.year, \
     i.overview, i.palette_seed, i.series_id, s.title AS series_title, l.name AS library_name";

async fn fetch_watch_items(
    db: &Db,
    allowed: &[i64],
    tags: &ResolvedTags,
    mode: TextMode<'_>,
    fetch_limit: usize,
) -> Result<Vec<FtsHit>, sqlx::Error> {
    if allowed.is_empty() {
        return Ok(Vec::new());
    }
    let mut sql = SqlBuilder::new();
    match mode {
        TextMode::Fts(tokens) => {
            let Some(fts_query) = fts_expression(tokens) else {
                return Ok(Vec::new());
            };
            let match_ph = sql.bind_text(fts_query);
            let in_ph = sql.bind_int_list(allowed);
            sql.push(&format!(
                "SELECT {WATCH_ITEM_COLUMNS}, (f.rid IS NOT NULL) AS direct_match
                 FROM watch_items i
                 JOIN libraries l ON l.id = i.library_id AND l.space = 'watch'
                 LEFT JOIN watch_series s ON s.id = i.series_id AND s.library_id = i.library_id
                 LEFT JOIN (SELECT rowid AS rid, bm25(watch_items_fts, 10.0, 5.0, 1.0) AS rank
                            FROM watch_items_fts WHERE watch_items_fts MATCH {match_ph}) f
                        ON f.rid = i.id
                 WHERE i.library_id IN ({in_ph}) AND i.kind IN ('film', 'episode')
                   AND (f.rid IS NOT NULL OR (i.series_id IS NOT NULL AND i.series_id IN (
                        SELECT s2.id FROM watch_series s2
                        WHERE s2.library_id = i.library_id AND ("
            ));
            push_like_all(&mut sql, tokens, &["s2.title", "s2.overview"]);
            sql.push(")))");
            push_tag_filters(&mut sql, "i.id", &WATCH_TAGS, tags);
            let limit_ph = sql.bind_int(limit_i64(fetch_limit));
            sql.push(&format!(
                " ORDER BY (f.rid IS NULL) ASC, coalesce(f.rank, 0.0) ASC, \
                 i.sort_title COLLATE NOCASE ASC, i.id ASC LIMIT {limit_ph}"
            ));
        }
        TextMode::Like(tokens) => {
            let in_ph = sql.bind_int_list(allowed);
            sql.push(&format!(
                "SELECT {WATCH_ITEM_COLUMNS}, 1 AS direct_match
                 FROM watch_items i
                 JOIN libraries l ON l.id = i.library_id AND l.space = 'watch'
                 LEFT JOIN watch_series s ON s.id = i.series_id AND s.library_id = i.library_id
                 WHERE i.library_id IN ({in_ph}) AND i.kind IN ('film', 'episode') AND ("
            ));
            push_like_all(&mut sql, tokens, &["i.title", "s.title", "i.overview"]);
            sql.push(")");
            push_tag_filters(&mut sql, "i.id", &WATCH_TAGS, tags);
            let limit_ph = sql.bind_int(limit_i64(fetch_limit));
            sql.push(&format!(
                " ORDER BY i.sort_title COLLATE NOCASE ASC, i.id ASC LIMIT {limit_ph}"
            ));
        }
        TextMode::TagOnly => {
            let in_ph = sql.bind_int_list(allowed);
            sql.push(&format!(
                "SELECT {WATCH_ITEM_COLUMNS}, 1 AS direct_match
                 FROM watch_items i
                 JOIN libraries l ON l.id = i.library_id AND l.space = 'watch'
                 LEFT JOIN watch_series s ON s.id = i.series_id AND s.library_id = i.library_id
                 WHERE i.library_id IN ({in_ph}) AND i.kind IN ('film', 'episode')"
            ));
            push_tag_filters(&mut sql, "i.id", &WATCH_TAGS, tags);
            let limit_ph = sql.bind_int(limit_i64(fetch_limit));
            sql.push(&format!(
                " ORDER BY i.sort_title COLLATE NOCASE ASC, i.id ASC LIMIT {limit_ph}"
            ));
        }
    }
    let rows = sql.into_query().fetch_all(db.library()).await?;
    rows.iter().map(parse_watch_item_row).collect()
}

async fn fetch_watch_series_like(
    db: &Db,
    allowed: &[i64],
    tokens: &[String],
    limit: usize,
) -> Result<Vec<FtsHit>, sqlx::Error> {
    if allowed.is_empty() {
        return Ok(Vec::new());
    }
    let mut sql = SqlBuilder::new();
    let in_ph = sql.bind_int_list(allowed);
    sql.push(&format!(
        "SELECT s.id, s.library_id, s.title, s.sort_title, s.year, s.overview,
                s.palette_seed, l.name AS library_name
         FROM watch_series s
         JOIN libraries l ON l.id = s.library_id AND l.space = 'watch'
         WHERE s.library_id IN ({in_ph})"
    ));
    if !tokens.is_empty() {
        sql.push(" AND (");
        push_like_all(&mut sql, tokens, &["s.title", "s.overview"]);
        sql.push(")");
    }
    let limit_ph = sql.bind_int(limit_i64(limit));
    sql.push(&format!(
        " ORDER BY s.sort_title COLLATE NOCASE ASC, s.id ASC LIMIT {limit_ph}"
    ));
    let rows = sql.into_query().fetch_all(db.library()).await?;
    rows.iter().map(parse_watch_series_row).collect()
}

fn parse_watch_item_row(row: &sqlx::sqlite::SqliteRow) -> Result<FtsHit, sqlx::Error> {
    let id: i64 = row.try_get("id")?;
    let kind: String = row.try_get("kind")?;
    let series_id: Option<i64> = row.try_get("series_id")?;
    let series_title: Option<String> = row.try_get("series_title")?;
    let direct_match: i64 = row.try_get("direct_match")?;
    Ok(FtsHit {
        entry_id: id,
        subtitle: if kind == "episode" {
            series_title
        } else {
            None
        },
        route: format!("/watch/item/{id}"),
        library_id: row.try_get("library_id")?,
        library_name: row.try_get("library_name")?,
        title: row.try_get("title")?,
        sort_key: row.try_get::<String, _>("sort_title")?.to_lowercase(),
        year: row.try_get("year")?,
        overview: row.try_get("overview")?,
        palette_seed: row
            .try_get::<Option<i64>, _>("palette_seed")?
            .map(|seed| seed as u32),
        series_id,
        kind,
        score: 0.0,
        direct_match: direct_match != 0,
    })
}

fn parse_watch_series_row(row: &sqlx::sqlite::SqliteRow) -> Result<FtsHit, sqlx::Error> {
    let id: i64 = row.try_get("id")?;
    Ok(FtsHit {
        entry_id: id,
        kind: "series".to_owned(),
        title: row.try_get("title")?,
        sort_key: row.try_get::<String, _>("sort_title")?.to_lowercase(),
        subtitle: None,
        year: row.try_get("year")?,
        overview: row.try_get("overview")?,
        palette_seed: row
            .try_get::<Option<i64>, _>("palette_seed")?
            .map(|seed| seed as u32),
        library_id: row.try_get("library_id")?,
        library_name: row.try_get("library_name")?,
        route: format!("/watch/series/{id}"),
        series_id: None,
        score: 0.0,
        direct_match: true,
    })
}

// ---------------------------------------------------------------------------
// Read queries
// ---------------------------------------------------------------------------

const READ_WORK_COLUMNS: &str = "w.id, w.library_id, w.kind, w.title, w.sort_title, w.author, \
     w.year, w.overview, w.palette_seed, l.name AS library_name";

async fn fetch_read_works(
    db: &Db,
    scope: &LibraryScope,
    tags: &ResolvedTags,
    mode: TextMode<'_>,
    fetch_limit: usize,
) -> Result<Vec<FtsHit>, sqlx::Error> {
    let mut sql = SqlBuilder::new();
    match mode {
        TextMode::Fts(tokens) => {
            let Some(fts_query) = fts_expression(tokens) else {
                return Ok(Vec::new());
            };
            let match_ph = sql.bind_text(fts_query);
            sql.push(&format!(
                "SELECT {READ_WORK_COLUMNS}
                 FROM read_works w
                 JOIN (SELECT rowid AS rid, bm25(read_works_fts, 10.0, 5.0, 4.0, 1.0) AS rank
                       FROM read_works_fts WHERE read_works_fts MATCH {match_ph}) f
                        ON f.rid = w.id
                 LEFT JOIN libraries l ON l.id = w.library_id AND l.space = 'read'
                 WHERE "
            ));
            push_read_acl(&mut sql, scope);
            push_tag_filters(&mut sql, "w.id", &READ_TAGS, tags);
            let limit_ph = sql.bind_int(limit_i64(fetch_limit));
            sql.push(&format!(
                " ORDER BY f.rank ASC, w.sort_title COLLATE NOCASE ASC, w.id ASC LIMIT {limit_ph}"
            ));
        }
        TextMode::Like(tokens) => {
            sql.push(&format!(
                "SELECT {READ_WORK_COLUMNS}
                 FROM read_works w
                 LEFT JOIN libraries l ON l.id = w.library_id AND l.space = 'read'
                 WHERE "
            ));
            push_read_acl(&mut sql, scope);
            sql.push(" AND (");
            push_like_all(&mut sql, tokens, &["w.title", "w.author", "w.overview"]);
            sql.push(")");
            push_tag_filters(&mut sql, "w.id", &READ_TAGS, tags);
            let limit_ph = sql.bind_int(limit_i64(fetch_limit));
            sql.push(&format!(
                " ORDER BY w.sort_title COLLATE NOCASE ASC, w.id ASC LIMIT {limit_ph}"
            ));
        }
        TextMode::TagOnly => {
            sql.push(&format!(
                "SELECT {READ_WORK_COLUMNS}
                 FROM read_works w
                 LEFT JOIN libraries l ON l.id = w.library_id AND l.space = 'read'
                 WHERE "
            ));
            push_read_acl(&mut sql, scope);
            push_tag_filters(&mut sql, "w.id", &READ_TAGS, tags);
            let limit_ph = sql.bind_int(limit_i64(fetch_limit));
            sql.push(&format!(
                " ORDER BY w.sort_title COLLATE NOCASE ASC, w.id ASC LIMIT {limit_ph}"
            ));
        }
    }
    let rows = sql.into_query().fetch_all(db.library()).await?;
    rows.iter().map(parse_read_work_row).collect()
}

async fn fetch_read_series_like(
    db: &Db,
    allowed: &[i64],
    tokens: &[String],
    limit: usize,
) -> Result<Vec<FtsHit>, sqlx::Error> {
    if allowed.is_empty() {
        return Ok(Vec::new());
    }
    let mut sql = SqlBuilder::new();
    let in_ph = sql.bind_int_list(allowed);
    sql.push(&format!(
        "SELECT s.id, s.library_id, s.title, s.sort_title, s.year, s.overview,
                s.palette_seed, l.name AS library_name
         FROM read_series s
         JOIN libraries l ON l.id = s.library_id AND l.space = 'read'
         WHERE s.library_id IN ({in_ph})"
    ));
    if !tokens.is_empty() {
        sql.push(" AND (");
        push_like_all(&mut sql, tokens, &["s.title", "s.overview"]);
        sql.push(")");
    }
    let limit_ph = sql.bind_int(limit_i64(limit));
    sql.push(&format!(
        " ORDER BY s.sort_title COLLATE NOCASE ASC, s.id ASC LIMIT {limit_ph}"
    ));
    let rows = sql.into_query().fetch_all(db.library()).await?;
    rows.iter().map(parse_read_series_row).collect()
}

fn parse_read_work_row(row: &sqlx::sqlite::SqliteRow) -> Result<FtsHit, sqlx::Error> {
    let id: i64 = row.try_get("id")?;
    let library_id: Option<i64> = row.try_get("library_id")?;
    let library_name: Option<String> = row.try_get("library_name")?;
    Ok(FtsHit {
        entry_id: id,
        kind: row.try_get("kind")?,
        title: row.try_get("title")?,
        sort_key: row.try_get::<String, _>("sort_title")?.to_lowercase(),
        subtitle: row.try_get("author")?,
        year: row.try_get("year")?,
        overview: row.try_get("overview")?,
        palette_seed: row
            .try_get::<Option<i64>, _>("palette_seed")?
            .map(|seed| seed as u32),
        library_id: library_id.unwrap_or(0),
        library_name: library_name.unwrap_or_else(|| AO3_LIBRARY_NAME.to_owned()),
        route: format!("/read/work/{id}"),
        series_id: None,
        score: 0.0,
        direct_match: true,
    })
}

fn parse_read_series_row(row: &sqlx::sqlite::SqliteRow) -> Result<FtsHit, sqlx::Error> {
    let id: i64 = row.try_get("id")?;
    Ok(FtsHit {
        entry_id: id,
        kind: "series".to_owned(),
        title: row.try_get("title")?,
        sort_key: row.try_get::<String, _>("sort_title")?.to_lowercase(),
        subtitle: None,
        year: row.try_get("year")?,
        overview: row.try_get("overview")?,
        palette_seed: row
            .try_get::<Option<i64>, _>("palette_seed")?
            .map(|seed| seed as u32),
        library_id: row.try_get("library_id")?,
        library_name: row.try_get("library_name")?,
        route: format!("/read/series/{id}"),
        series_id: None,
        score: 0.0,
        direct_match: true,
    })
}

// ---------------------------------------------------------------------------
// Shared SQL fragments and scoring helpers
// ---------------------------------------------------------------------------

/// Append `@tag` include (`AND EXISTS`) and `!@tag` exclude (`AND NOT EXISTS`)
/// predicates for a Watch item or Read work row using resolved tag ids.
pub(super) fn push_tag_filters(
    sql: &mut SqlBuilder,
    entry_expr: &str,
    tables: &TagTables,
    tags: &ResolvedTags,
) {
    for ids in &tags.include {
        if ids.is_empty() {
            // Tag does not exist in this space: no entry can satisfy the include.
            sql.push(" AND 0");
            continue;
        }
        let id_list = sql.bind_int_list(ids);
        sql.push(&format!(
            " AND EXISTS (SELECT 1 FROM {} lt WHERE lt.{} = {entry_expr} AND lt.tag_id IN ({id_list}))",
            tables.links, tables.entry_column
        ));
    }
    for ids in &tags.exclude {
        if ids.is_empty() {
            continue;
        }
        let id_list = sql.bind_int_list(ids);
        sql.push(&format!(
            " AND NOT EXISTS (SELECT 1 FROM {} lt WHERE lt.{} = {entry_expr} AND lt.tag_id IN ({id_list}))",
            tables.links, tables.entry_column
        ));
    }
}

/// Append one `AND`-ed `LIKE` group per token over the given trusted columns
/// (`coalesce(col, '') LIKE ?N ESCAPE '\'`). The same token placeholder is
/// reused across columns.
pub(super) fn push_like_all(sql: &mut SqlBuilder, tokens: &[String], columns: &[&str]) {
    for (token_index, token) in tokens.iter().enumerate() {
        if token_index > 0 {
            sql.push(" AND ");
        }
        let pattern_ph = sql.bind_text(like_pattern(token));
        sql.push("(");
        for (column_index, column) in columns.iter().enumerate() {
            if column_index > 0 {
                sql.push(" OR ");
            }
            sql.push(&format!(
                "coalesce({column}, '') LIKE {pattern_ph} ESCAPE '\\'"
            ));
        }
        sql.push(")");
    }
}

/// Read ACL + `@<Library>` predicate.
fn push_read_acl(sql: &mut SqlBuilder, scope: &LibraryScope) {
    match (scope.ids.is_empty(), scope.allow_ao3) {
        (true, true) => sql.push("(w.library_id IS NULL)"),
        (true, false) => sql.push("(0)"),
        (false, true) => {
            let in_ph = sql.bind_int_list(&scope.ids);
            sql.push(&format!(
                "(w.library_id IN ({in_ph}) OR w.library_id IS NULL)"
            ));
        }
        (false, false) => {
            let in_ph = sql.bind_int_list(&scope.ids);
            sql.push(&format!("(w.library_id IN ({in_ph}))"));
        }
    }
}

/// Build a safe FTS5 `MATCH` expression: every alphanumeric token is quoted
/// (embedded quotes doubled) and joined with `AND`, so user input can never
/// inject FTS operators or column filters.
pub(super) fn fts_expression(tokens: &[String]) -> Option<String> {
    if tokens.is_empty() {
        return None;
    }
    let terms: Vec<String> = tokens
        .iter()
        .map(|token| format!("\"{}\"", token.replace('"', "\"\"")))
        .collect();
    Some(terms.join(" AND "))
}

fn looks_like_fts_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("fts") || lower.contains("syntax error")
}

pub(super) fn is_fts_query_error(err: &sqlx::Error) -> bool {
    match err {
        sqlx::Error::Database(db_err) => looks_like_fts_error(db_err.message()),
        _ => false,
    }
}

/// Relevance for LIKE-retried rows: title `1.0`, subtitle/series `0.8`, other
/// (cross-field/overview) `0.7`.
pub(super) fn like_score(tokens: &[String], title: &str, subtitle: Option<&str>) -> f32 {
    let title_lower = title.to_lowercase();
    if tokens
        .iter()
        .all(|token| title_lower.contains(&token.to_lowercase()))
    {
        return TEXT_MATCH_SCORE;
    }
    if let Some(subtitle) = subtitle {
        let subtitle_lower = subtitle.to_lowercase();
        if tokens
            .iter()
            .all(|token| subtitle_lower.contains(&token.to_lowercase()))
        {
            return SERIES_TITLE_MATCH_SCORE;
        }
    }
    CROSS_FIELD_SCORE
}

#[cfg(test)]
#[path = "fts_tests.rs"]
mod tests;
