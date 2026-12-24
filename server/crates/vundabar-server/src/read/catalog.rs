//! Read catalog routes: ACL-filtered libraries, keyset-paginated work listings,
//! facets, work/series detail payloads and library-sequence neighbors.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use sqlx::Row;
use vundabar_types::{
    LibraryDto, MediaSpace, PageInfo, ReadFacetsDto, ReadSeriesDetail, ReadWorkDetail,
    ReadWorkKind, ReadWorksPage, ReadWorksQuery,
};

use crate::auth::acl::{accessible_libraries, library_dtos};
use crate::auth::extractors::AuthUser;
use crate::db::Db;
use crate::error::{AppError, AppResult};
use crate::http::extract::ApiQuery;
use crate::read::access::{
    ReadWorkRow, load_series, require_read_library_access, require_series_access,
    require_work_access,
};
use crate::read::catalog_queries::{
    build_card, build_cards, clamp_limit, decode_cursor, encode_cursor, list_series_works,
    load_annotations, load_bookmarks, load_chapters, metadata_source, placeholders,
    resolve_neighbors, series_palette, series_summary, work_from_row, work_palette,
};
use crate::state::AppState;

/// Routes for the catalog module.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/read/libraries", get(list_libraries))
        .route("/api/v1/read/libraries/{id}/works", get(list_library_works))
        .route(
            "/api/v1/read/libraries/{id}/facets",
            get(get_library_facets),
        )
        .route("/api/v1/read/works/{id}", get(get_work))
        .route("/api/v1/read/series/{id}", get(get_series))
        .route("/api/v1/read/works/{id}/neighbors", get(get_neighbors))
}

/// ACL-filtered Read libraries.
async fn list_libraries(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
) -> AppResult<Json<Vec<LibraryDto>>> {
    auth.require_scope(vundabar_types::ApiKeyScope::ReadRead)?;
    let libraries = accessible_libraries(&state.db, &auth, MediaSpace::Read).await?;
    Ok(Json(libraries))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortField {
    Title,
    Year,
    Added,
    Progress,
}

impl SortField {
    fn parse(raw: Option<&str>) -> AppResult<Self> {
        match raw
            .map(|value| value.trim().to_ascii_lowercase())
            .as_deref()
        {
            None | Some("") | Some("title") => Ok(Self::Title),
            Some("year") => Ok(Self::Year),
            Some("added") | Some("recent") => Ok(Self::Added),
            Some("progress") | Some("reading") => Ok(Self::Progress),
            Some(other) => Err(AppError::validation(format!(
                "unsupported sort '{other}' (expected title|year|added|progress)"
            ))),
        }
    }

    fn default_desc(self) -> bool {
        !matches!(self, Self::Title)
    }

    fn key_expr(self) -> &'static str {
        match self {
            Self::Title => "w.sort_title",
            Self::Year => "COALESCE(w.year, 0)",
            Self::Added => "w.added_at",
            Self::Progress => "COALESCE(p.pct, 0.0)",
        }
    }
}

fn parse_order(raw: Option<&str>, sort: SortField) -> AppResult<bool> {
    match raw
        .map(|value| value.trim().to_ascii_lowercase())
        .as_deref()
    {
        None | Some("") => Ok(sort.default_desc()),
        Some("asc") | Some("ascending") => Ok(false),
        Some("desc") | Some("descending") => Ok(true),
        Some(other) => Err(AppError::validation(format!(
            "unsupported order '{other}' (expected asc|desc)"
        ))),
    }
}

/// Escape `%`, `_` and `\` for a `LIKE ... ESCAPE '\'` pattern.
fn like_pattern(query: &str) -> String {
    let mut out = String::with_capacity(query.len() + 2);
    out.push('%');
    for ch in query.chars() {
        if matches!(ch, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('%');
    out
}

struct ListFilters<'a> {
    account_id: i64,
    library_id: i64,
    sort: SortField,
    desc: bool,
    unread: bool,
    tag: Option<&'a str>,
    author: Option<&'a str>,
    kind: Option<&'a str>,
    q: Option<&'a str>,
}

async fn list_library_works(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(library_id): Path<i64>,
    ApiQuery(query): ApiQuery<ReadWorksQuery>,
) -> AppResult<Json<ReadWorksPage>> {
    let library = require_read_library_access(&state.db, &auth, library_id).await?;
    let sort = SortField::parse(query.sort.as_deref())?;
    let desc = parse_order(query.order.as_deref(), sort)?;
    let limit = clamp_limit(query.limit, 24);
    let kind = match query
        .kind
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
    {
        Some(raw) => {
            let parsed = ReadWorkKind::parse(&raw.to_ascii_lowercase())
                .ok_or_else(|| AppError::validation("unsupported kind filter"))?;
            Some(parsed.as_str())
        }
        None => None,
    };
    let filter = ListFilters {
        account_id: auth.account.id,
        library_id,
        sort,
        desc,
        unread: query.unread == Some(true),
        tag: query
            .tag
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty()),
        author: query
            .author
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty()),
        kind,
        q: query.q.as_deref().map(str::trim).filter(|v| !v.is_empty()),
    };
    let cursor = match query.cursor.as_deref().filter(|raw| !raw.trim().is_empty()) {
        Some(raw) => Some(decode_cursor(raw)?),
        None => None,
    };

    let (rows, next_cursor) = query_works_page(&state.db, &filter, cursor, limit).await?;
    let works = build_cards(&state.db, auth.account.id, &rows).await?;
    let library_dto = library_dtos(&state.db, vec![library])
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| AppError::internal("failed to build library descriptor"))?;
    let page = PageInfo {
        limit,
        next_cursor: next_cursor.clone(),
        total: None,
    };
    Ok(Json(ReadWorksPage {
        library: library_dto,
        works,
        page,
        next_cursor,
    }))
}

async fn query_works_page(
    db: &Db,
    filter: &ListFilters<'_>,
    cursor: Option<(serde_json::Value, i64)>,
    limit: u32,
) -> AppResult<(Vec<ReadWorkRow>, Option<String>)> {
    let mut sql = String::from(
        "SELECT w.id, w.library_id, w.series_id, w.kind, w.format, w.title, w.sort_title, w.author, w.year, w.overview, w.language, w.page_count, w.chapter_count, w.word_count, w.palette_seed, w.cover_rel, w.fs_path, w.fs_size, w.fs_mtime_ns, w.source, w.external_id, w.metadata_json, w.added_at, w.updated_at, COALESCE(p.pct, 0.0) AS sort_pct FROM read_works w LEFT JOIN read_progress p ON p.account_id = ?1 AND p.work_id = w.id WHERE w.library_id = ?2",
    );
    // Bind order mirrors the SQL: account, library, filters..., cursor, limit.
    let mut next_index = 3usize;
    let mut clauses: Vec<String> = Vec::new();
    if filter.kind.is_some() {
        clauses.push(format!("w.kind = ?{next_index}"));
        next_index += 1;
    }
    if filter.tag.is_some() {
        clauses.push(format!(
            "EXISTS (SELECT 1 FROM read_work_tags wt JOIN read_tags t ON t.id = wt.tag_id WHERE wt.work_id = w.id AND t.name = ?{next_index} COLLATE NOCASE)"
        ));
        next_index += 1;
    }
    if filter.author.is_some() {
        clauses.push(format!(
            "(EXISTS (SELECT 1 FROM read_work_authors wa JOIN read_authors a ON a.id = wa.author_id WHERE wa.work_id = w.id AND a.name = ?{next_index} COLLATE NOCASE) OR w.author = ?{} COLLATE NOCASE)",
            next_index + 1
        ));
        next_index += 2;
    }
    if filter.q.is_some() {
        clauses.push(format!(
            "(w.title LIKE ?{next_index} ESCAPE '\\' OR COALESCE(w.author, '') LIKE ?{} ESCAPE '\\' OR COALESCE(w.overview, '') LIKE ?{} ESCAPE '\\')",
            next_index + 1,
            next_index + 2
        ));
        next_index += 3;
    }
    if filter.unread {
        clauses.push("(p.work_id IS NULL OR p.pct <= 0.0)".to_owned());
    }
    if let Some((_, _)) = &cursor {
        let op = if filter.desc { "<" } else { ">" };
        clauses.push(format!(
            "({}, w.id) {op} (?{next_index}, ?{})",
            filter.sort.key_expr(),
            next_index + 1
        ));
        next_index += 2;
    }
    if !clauses.is_empty() {
        sql.push_str(" AND ");
        sql.push_str(&clauses.join(" AND "));
    }
    let direction = if filter.desc { "DESC" } else { "ASC" };
    sql.push_str(&format!(
        " ORDER BY {} {direction}, w.id {direction} LIMIT ?{next_index}",
        filter.sort.key_expr()
    ));

    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(filter.account_id)
        .bind(filter.library_id);
    if let Some(kind) = filter.kind {
        query = query.bind(kind.to_owned());
    }
    if let Some(tag) = filter.tag {
        query = query.bind(tag.to_owned());
    }
    if let Some(author) = filter.author {
        query = query.bind(author.to_owned()).bind(author.to_owned());
    }
    if let Some(raw) = filter.q {
        let pattern = like_pattern(raw);
        query = query
            .bind(pattern.clone())
            .bind(pattern.clone())
            .bind(pattern);
    }
    if let Some((key, id)) = &cursor {
        query = match filter.sort {
            SortField::Title => query.bind(key.as_str().unwrap_or_default().to_owned()),
            SortField::Year | SortField::Added => query.bind(key.as_i64().unwrap_or(0)),
            SortField::Progress => query.bind(key.as_f64().unwrap_or(0.0)),
        };
        query = query.bind(*id);
    }
    query = query.bind(i64::from(limit) + 1);

    let fetched = query.fetch_all(db.library()).await?;
    let has_more = fetched.len() > limit as usize;
    let take = limit as usize;
    let mut rows: Vec<ReadWorkRow> = Vec::with_capacity(take);
    let mut progress_values: Vec<f64> = Vec::with_capacity(take);
    for row in fetched.iter().take(take) {
        rows.push(work_from_row(row)?);
        progress_values.push(row.try_get("sort_pct")?);
    }
    let next_cursor = if has_more {
        rows.last().map(|last| {
            let key = match filter.sort {
                SortField::Title => serde_json::Value::String(last.sort_title.clone()),
                SortField::Year => serde_json::json!(last.year.unwrap_or(0)),
                SortField::Added => serde_json::json!(last.added_at),
                SortField::Progress => {
                    serde_json::json!(progress_values.last().copied().unwrap_or(0.0))
                }
            };
            encode_cursor(key, last.id)
        })
    } else {
        None
    };
    Ok((rows, next_cursor))
}

async fn get_library_facets(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(library_id): Path<i64>,
) -> AppResult<Json<ReadFacetsDto>> {
    let _library = require_read_library_access(&state.db, &auth, library_id).await?;
    let db = &state.db;
    let tags: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT t.name FROM read_work_tags wt JOIN read_tags t ON t.id = wt.tag_id JOIN read_works w ON w.id = wt.work_id WHERE w.library_id = ?1",
    )
    .bind(library_id)
    .fetch_all(db.library())
    .await?;
    let mut tags = tags;
    tags.sort_by_key(|tag| tag.to_lowercase());
    tags.dedup_by(|a, b| a.eq_ignore_ascii_case(b));

    let mut years: Vec<i32> = sqlx::query_scalar(
        "SELECT DISTINCT year FROM read_works WHERE library_id = ?1 AND year IS NOT NULL ORDER BY year DESC",
    )
    .bind(library_id)
    .fetch_all(db.library())
    .await?;
    years.dedup();

    let mut authors: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT a.name FROM read_authors a JOIN read_work_authors wa ON wa.author_id = a.id JOIN read_works w ON w.id = wa.work_id WHERE w.library_id = ?1 ORDER BY a.name COLLATE NOCASE",
    )
    .bind(library_id)
    .fetch_all(db.library())
    .await?;
    // Fallback for rows whose author string was not normalized into read_authors.
    let author_strings: Vec<String> = sqlx::query_scalar(
        "SELECT author FROM read_works WHERE library_id = ?1 AND author IS NOT NULL AND author <> ''",
    )
    .bind(library_id)
    .fetch_all(db.library())
    .await?;
    for raw in author_strings {
        for part in raw.split(',') {
            let name = part.trim();
            if name.is_empty() {
                continue;
            }
            if !authors
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(name))
            {
                authors.push(name.to_owned());
            }
        }
    }
    authors.sort_by_key(|author| author.to_lowercase());
    authors.dedup_by(|a, b| a.eq_ignore_ascii_case(b));

    let mut kinds: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT kind FROM read_works WHERE library_id = ?1 ORDER BY kind",
    )
    .bind(library_id)
    .fetch_all(db.library())
    .await?;
    kinds.sort();
    kinds.dedup();

    Ok(Json(ReadFacetsDto {
        tags,
        years,
        authors,
        kinds,
    }))
}

async fn get_work(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(work_id): Path<i64>,
) -> AppResult<Json<ReadWorkDetail>> {
    let (work, _library) = require_work_access(&state.db, &auth, work_id).await?;
    let account_id = auth.account.id;
    let db = &state.db;
    let card = build_card(db, account_id, &work).await?;
    let neighbors = resolve_neighbors(db, account_id, &work).await?;
    let chapters = load_chapters(db, work.id).await?;
    let palette = work_palette(db, work.id, work.series_id).await?;
    let bookmarks = load_bookmarks(db, account_id, work.id).await?;
    let annotations = load_annotations(db, account_id, work.id).await?;
    let collections =
        crate::collections::collection_refs_for(db, account_id, MediaSpace::Read, work.id).await?;
    let series = match work.series_id {
        Some(series_id) => match load_series(db, series_id).await {
            Ok(series_row) => Some(series_summary(db, &series_row).await?),
            Err(_) => None,
        },
        None => None,
    };
    Ok(Json(ReadWorkDetail {
        work: card,
        palette,
        chapters,
        neighbors,
        bookmarks,
        annotations,
        collections,
        series,
        language: work.language.clone(),
        source_path: work.fs_path.clone(),
        metadata_source: metadata_source(&work),
    }))
}

async fn get_series(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(series_id): Path<i64>,
) -> AppResult<Json<ReadSeriesDetail>> {
    let (series, _library) = require_series_access(&state.db, &auth, series_id).await?;
    let db = &state.db;
    let account_id = auth.account.id;
    let works = list_series_works(db, series.id).await?;
    let cards = build_cards(db, account_id, &works).await?;
    let summary = series_summary(db, &series).await?;
    let work_ids: Vec<i64> = works.iter().map(|work| work.id).collect();
    let palette = series_palette(db, series.id, &work_ids).await?;
    let collections =
        crate::collections::collection_refs_for(db, account_id, MediaSpace::Read, series.id)
            .await?;
    let resume_work = resolve_resume_work(db, account_id, &works, &cards).await?;
    Ok(Json(ReadSeriesDetail {
        series: summary,
        works: cards,
        palette,
        collections,
        resume_work,
    }))
}

async fn resolve_resume_work(
    db: &Db,
    account_id: i64,
    works: &[ReadWorkRow],
    cards: &[vundabar_types::ReadWorkCard],
) -> AppResult<Option<vundabar_types::ReadWorkCard>> {
    if works.is_empty() {
        return Ok(None);
    }
    let ids: Vec<i64> = works.iter().map(|work| work.id).collect();
    let in_sql = placeholders(2, ids.len());
    let sql = format!(
        "SELECT work_id FROM read_progress WHERE account_id = ?1 AND work_id IN ({in_sql}) ORDER BY updated_at DESC, work_id ASC LIMIT 1"
    );
    let mut query = sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(sql)).bind(account_id);
    for id in &ids {
        query = query.bind(*id);
    }
    let recent: Option<i64> = query.fetch_optional(db.library()).await?;
    if let Some(work_id) = recent
        && let Some(card) = cards.iter().find(|card| card.id == work_id)
    {
        return Ok(Some(card.clone()));
    }
    Ok(cards.first().cloned())
}

async fn get_neighbors(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(work_id): Path<i64>,
) -> AppResult<Json<vundabar_types::NeighborsDto>> {
    let (work, _library) = require_work_access(&state.db, &auth, work_id).await?;
    let neighbors = resolve_neighbors(&state.db, auth.account.id, &work).await?;
    Ok(Json(neighbors))
}
