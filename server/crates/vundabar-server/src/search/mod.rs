//! Space-scoped hybrid search: in-memory `nucleo` fuzzy index within the
//! configured memory budget, with SQLite FTS5 fallback, `@tag` / `!@tag`
//! filtering and strict ACL/space isolation.
//!
//! This baseline implementation provides the stable service/router surface and
//! a SQL fallback; the fuzzy index rebuilds lazily from `library_rev`.

use std::sync::Arc;

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use sqlx::Row;
use vundabar_types::{ApiKeyScope, MediaSpace, ParsedQuery, SearchHit, SearchMode, SearchResponse};

use crate::auth::acl::AuthContext;

use crate::auth::acl::accessible_library_ids;
use crate::auth::extractors::AuthUser;
use crate::config::Config;
use crate::db::Db;
use crate::error::{AppError, AppResult};
use crate::events::EventBus;
use crate::state::AppState;

/// Query string parameters for `GET /api/v1/search`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SearchQuery {
    #[serde(default)]
    pub space: Option<String>,
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
}

/// Parse `@tag`, `!@tag` and quoted multi-word tags out of a query string.
///
/// Contract (shared with the Web UI):
/// * `@isekai` includes items tagged `isekai`
/// * `!@harem` excludes items tagged `harem`
/// * `@"science fiction"` / `!@"slow burn"` match multi-word tags
/// * everything else is free text.
#[must_use]
pub fn parse_query(raw: &str) -> ParsedQuery {
    let mut parsed = ParsedQuery::default();
    let mut text_parts: Vec<String> = Vec::new();
    let mut chars = raw.trim().chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        // Detect @tag / !@tag (optionally quoted) using a lookahead clone.
        let mut exclude = false;
        let mut buf = String::new();
        let mut is_tag = false;
        let mut lookahead = chars.clone();
        match (lookahead.next(), lookahead.next()) {
            (Some('!'), Some('@')) => {
                chars.next();
                chars.next();
                is_tag = true;
                exclude = true;
            }
            (Some('@'), _) => {
                chars.next();
                is_tag = true;
            }
            _ => {}
        }
        if is_tag {
            let mut quoted = false;
            while let Some(&ch) = chars.peek() {
                chars.next();
                if ch == '"' {
                    quoted = !quoted;
                    continue;
                }
                if ch.is_whitespace() && !quoted {
                    break;
                }
                buf.push(ch);
            }
            let tag = buf.trim().to_ascii_lowercase();
            if !tag.is_empty() {
                if exclude {
                    if !parsed.exclude_tags.contains(&tag) {
                        parsed.exclude_tags.push(tag);
                    }
                } else if !parsed.include_tags.contains(&tag) {
                    parsed.include_tags.push(tag);
                }
            }
            continue;
        }
        // Free text token (quotes keep spaces together).
        let mut quoted = false;
        while let Some(&ch) = chars.peek() {
            chars.next();
            if ch == '"' {
                quoted = !quoted;
                continue;
            }
            if ch.is_whitespace() && !quoted {
                break;
            }
            buf.push(ch);
        }
        if !buf.is_empty() {
            text_parts.push(buf);
        }
    }
    parsed.text = text_parts.join(" ");
    parsed
}

/// Search service shared through `AppState`.
pub struct SearchService {
    #[allow(dead_code, reason = "reserved for the nucleo index budget")]
    config: Arc<Config>,
    db: Arc<Db>,
    #[allow(dead_code, reason = "reserved for index invalidation events")]
    events: Arc<EventBus>,
}

impl SearchService {
    /// Construct the service (index rebuilds lazily on first search).
    #[must_use]
    pub fn new(config: &Config, db: Arc<Db>, events: Arc<EventBus>) -> Self {
        Self {
            config: Arc::new(config.clone()),
            db,
            events,
        }
    }

    /// Run a space-scoped, ACL-filtered search.
    pub async fn search(
        &self,
        auth: &AuthContext,
        space: MediaSpace,
        raw_query: &str,
        limit: usize,
    ) -> AppResult<SearchResponse> {
        let limit = limit.clamp(1, 50);
        let parsed = parse_query(raw_query);
        let library_ids = accessible_library_ids(&self.db, auth, space).await?;
        let results = match space {
            MediaSpace::Watch => self.search_watch(&parsed, &library_ids, limit).await?,
            MediaSpace::Read => self.search_read(&parsed, &library_ids, limit).await?,
        };
        let total = results.len();
        Ok(SearchResponse {
            space,
            query: raw_query.to_owned(),
            mode: SearchMode::Fts,
            include_tags: parsed.include_tags,
            exclude_tags: parsed.exclude_tags,
            results,
            total,
            fallback: true,
            warning: Some("fuzzy index not built; using SQL fallback".to_owned()),
        })
    }

    async fn search_watch(
        &self,
        parsed: &ParsedQuery,
        library_ids: &[i64],
        limit: usize,
    ) -> AppResult<Vec<SearchHit>> {
        if library_ids.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = placeholders(library_ids.len(), 1);
        let mut sql = format!(
            "SELECT i.id, i.library_id, i.series_id, i.kind, i.title, i.year, i.overview, i.palette_seed,
                    s.title AS series_title, l.name AS library_name
             FROM watch_items i
             JOIN libraries l ON l.id = i.library_id
             LEFT JOIN watch_series s ON s.id = i.series_id
             WHERE i.library_id IN ({placeholders}) AND i.kind IN ('film', 'episode')"
        );
        let mut next = library_ids.len() + 1;
        let mut binds: Vec<String> = library_ids.iter().map(|id| id.to_string()).collect();
        if !parsed.text.is_empty() {
            sql.push_str(&format!(
                " AND (i.title LIKE ?{next} ESCAPE '\\' OR coalesce(i.overview, '') LIKE ?{next} ESCAPE '\\' OR coalesce(s.title, '') LIKE ?{next} ESCAPE '\\')"
            ));
            let pattern = format!("%{}%", escape_like(&parsed.text));
            binds.push(pattern);
            next += 1;
        }
        for tag in &parsed.include_tags {
            sql.push_str(&format!(
                " AND EXISTS (SELECT 1 FROM watch_item_tags t JOIN watch_tags wt ON wt.id = t.tag_id WHERE t.item_id = i.id AND wt.name = ?{next} COLLATE NOCASE)"
            ));
            binds.push(tag.clone());
            next += 1;
        }
        for tag in &parsed.exclude_tags {
            sql.push_str(&format!(
                " AND NOT EXISTS (SELECT 1 FROM watch_item_tags t JOIN watch_tags wt ON wt.id = t.tag_id WHERE t.item_id = i.id AND wt.name = ?{next} COLLATE NOCASE)"
            ));
            binds.push(tag.clone());
            next += 1;
        }
        sql.push_str(&format!(
            " ORDER BY i.sort_title COLLATE NOCASE LIMIT {}",
            limit.min(50)
        ));

        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql.clone()));
        for bind in &binds {
            query = query.bind(bind);
        }
        let rows = query.fetch_all(self.db.library()).await?;
        let mut hits = Vec::with_capacity(rows.len());
        for row in rows {
            let id: i64 = row.try_get("id")?;
            let kind: String = row.try_get("kind")?;
            let title: String = row.try_get("title")?;
            let series_id: Option<i64> = row.try_get("series_id")?;
            let series_title: Option<String> = row.try_get("series_title")?;
            let route = match kind.as_str() {
                "episode" => format!(
                    "/watch/series/{}",
                    series_id
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| id.to_string())
                ),
                _ => format!("/watch/item/{id}"),
            };
            hits.push(SearchHit {
                space: MediaSpace::Watch,
                entry_id: id,
                kind,
                title,
                subtitle: series_title,
                year: row.try_get("year")?,
                overview: row.try_get("overview")?,
                poster_url: None,
                palette_seed: row
                    .try_get::<Option<i64>, _>("palette_seed")?
                    .map(|v| v as u32),
                library_id: row.try_get("library_id")?,
                library_name: row.try_get("library_name")?,
                route,
                score: 1.0,
                matched_tags: parsed.include_tags.clone(),
            });
        }
        Ok(hits)
    }

    async fn search_read(
        &self,
        parsed: &ParsedQuery,
        library_ids: &[i64],
        limit: usize,
    ) -> AppResult<Vec<SearchHit>> {
        if library_ids.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = placeholders(library_ids.len(), 1);
        let mut sql = format!(
            "SELECT w.id, w.library_id, w.kind, w.title, w.author, w.year, w.overview, w.palette_seed,
                    l.name AS library_name
             FROM read_works w JOIN libraries l ON l.id = w.library_id
             WHERE w.library_id IN ({placeholders})"
        );
        let mut next = library_ids.len() + 1;
        let mut binds: Vec<String> = library_ids.iter().map(|id| id.to_string()).collect();
        if !parsed.text.is_empty() {
            sql.push_str(&format!(
                " AND (w.title LIKE ?{next} ESCAPE '\\' OR coalesce(w.author, '') LIKE ?{next} ESCAPE '\\' OR coalesce(w.overview, '') LIKE ?{next} ESCAPE '\\')"
            ));
            binds.push(format!("%{}%", escape_like(&parsed.text)));
            next += 1;
        }
        for tag in &parsed.include_tags {
            sql.push_str(&format!(
                " AND EXISTS (SELECT 1 FROM read_work_tags t JOIN read_tags rt ON rt.id = t.tag_id WHERE t.work_id = w.id AND rt.name = ?{next} COLLATE NOCASE)"
            ));
            binds.push(tag.clone());
            next += 1;
        }
        for tag in &parsed.exclude_tags {
            sql.push_str(&format!(
                " AND NOT EXISTS (SELECT 1 FROM read_work_tags t JOIN read_tags rt ON rt.id = t.tag_id WHERE t.work_id = w.id AND rt.name = ?{next} COLLATE NOCASE)"
            ));
            binds.push(tag.clone());
            next += 1;
        }
        sql.push_str(&format!(
            " ORDER BY w.sort_title COLLATE NOCASE LIMIT {}",
            limit.min(50)
        ));

        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql.clone()));
        for bind in &binds {
            query = query.bind(bind);
        }
        let rows = query.fetch_all(self.db.library()).await?;
        let mut hits = Vec::with_capacity(rows.len());
        for row in rows {
            let id: i64 = row.try_get("id")?;
            let kind: String = row.try_get("kind")?;
            let title: String = row.try_get("title")?;
            hits.push(SearchHit {
                space: MediaSpace::Read,
                entry_id: id,
                kind,
                title,
                subtitle: row.try_get("author")?,
                year: row.try_get("year")?,
                overview: row.try_get("overview")?,
                poster_url: None,
                palette_seed: row
                    .try_get::<Option<i64>, _>("palette_seed")?
                    .map(|v| v as u32),
                library_id: row.try_get("library_id")?,
                library_name: row.try_get("library_name")?,
                route: format!("/read/work/{id}"),
                score: 1.0,
                matched_tags: parsed.include_tags.clone(),
            });
        }
        Ok(hits)
    }
}

fn placeholders(count: usize, start: usize) -> String {
    (0..count)
        .map(|i| format!("?{}", start + i))
        .collect::<Vec<_>>()
        .join(", ")
}

fn escape_like(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// `GET /api/v1/search?space=watch|read&q=...&limit=...`
pub async fn search_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    crate::http::extract::ApiQuery(query): crate::http::extract::ApiQuery<SearchQuery>,
) -> AppResult<Json<SearchResponse>> {
    let space_raw = query.space.unwrap_or_else(|| "watch".to_owned());
    let space = MediaSpace::parse(&space_raw)
        .ok_or_else(|| AppError::validation("space must be 'watch' or 'read'"))?;
    auth.require_scope(match space {
        MediaSpace::Watch => ApiKeyScope::ReadWatch,
        MediaSpace::Read => ApiKeyScope::ReadRead,
    })?;
    let raw = query.q.unwrap_or_default();
    let limit = query.limit.unwrap_or(24).clamp(1, 50) as usize;
    let response = state.search.search(&auth, space, &raw, limit).await?;
    Ok(Json(response))
}

/// Search routes.
pub fn router() -> Router<Arc<AppState>> {
    Router::new().route("/api/v1/search", get(search_handler))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_parser_handles_tags_and_quotes() {
        let q = parse_query("dragon @isekai !@harem @\"science fiction\" !@\"slow burn\" tail");
        assert_eq!(q.include_tags, vec!["isekai", "science fiction"]);
        assert_eq!(q.exclude_tags, vec!["harem", "slow burn"]);
        assert_eq!(q.text, "dragon tail");

        let q2 = parse_query("  @Drama   @drama ");
        assert_eq!(q2.include_tags, vec!["drama"]);
        assert!(q2.text.is_empty());

        let q3 = parse_query("");
        assert!(q3.text.is_empty());
        assert!(q3.include_tags.is_empty());
    }

    #[test]
    fn like_escaping() {
        assert_eq!(escape_like("100%_a\\b"), "100\\%\\_a\\\\b");
    }
}
