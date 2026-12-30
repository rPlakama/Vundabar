//! Watch library listing: keyset-paginated, filtered, sorted item queries and
//! facet aggregation. All SQL is built from audited static fragments with
//! bound parameters only (`?` placeholders, never interpolated user data).

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sqlx::Row;
use vundabar_types::watch::{WatchFacetsDto, WatchItemsQuery};

use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::watch::cards::{CARD_COLUMNS, CardSource, card_source_from_row};

/// Sort keys accepted by `GET /api/v1/watch/libraries/{id}/items`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Title,
    Year,
    Added,
    Duration,
    Rating,
}

impl SortKey {
    /// Parse the `sort` query parameter (default `title`).
    pub fn parse(raw: Option<&str>) -> AppResult<Self> {
        match raw.map(str::trim).filter(|s| !s.is_empty()) {
            None | Some("title") => Ok(Self::Title),
            Some("year") => Ok(Self::Year),
            Some("added") => Ok(Self::Added),
            Some("duration") => Ok(Self::Duration),
            Some("rating") => Ok(Self::Rating),
            Some(other) => Err(AppError::validation(format!(
                "invalid sort '{other}' (expected title|year|added|duration|rating)"
            ))),
        }
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Year => "year",
            Self::Added => "added",
            Self::Duration => "duration",
            Self::Rating => "rating",
        }
    }

    /// Natural default order when `order` is omitted: newest/highest first for
    /// year/added/rating, alphabetical/ascending for title/duration.
    #[must_use]
    pub fn default_order(self) -> SortOrder {
        match self {
            Self::Title | Self::Duration => SortOrder::Asc,
            Self::Year | Self::Added | Self::Rating => SortOrder::Desc,
        }
    }

    /// SQL expression used for both ordering and keyset comparison.
    #[must_use]
    fn expr(self) -> &'static str {
        match self {
            Self::Title => "i.sort_title",
            Self::Year => "COALESCE(i.year, 0)",
            Self::Added => "i.added_at",
            Self::Duration => "i.duration_ms",
            // Integer milli-rating keeps cursor equality exact (no float drift).
            Self::Rating => "CAST(ROUND(COALESCE(i.rating, 0.0) * 1000) AS INTEGER)",
        }
    }
}

/// Sort direction (`order=asc|desc`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    Asc,
    Desc,
}

impl SortOrder {
    /// Parse the `order` query parameter.
    pub fn parse(raw: Option<&str>, default: SortOrder) -> AppResult<Self> {
        match raw.map(str::trim).filter(|s| !s.is_empty()) {
            None => Ok(default),
            Some("asc") => Ok(Self::Asc),
            Some("desc") => Ok(Self::Desc),
            Some(other) => Err(AppError::validation(format!(
                "invalid order '{other}' (expected asc|desc)"
            ))),
        }
    }

    pub(crate) fn sql(self) -> &'static str {
        match self {
            Self::Asc => "ASC",
            Self::Desc => "DESC",
        }
    }

    pub(crate) fn op(self) -> &'static str {
        match self {
            Self::Asc => ">",
            Self::Desc => "<",
        }
    }
}

/// Decoded keyset cursor: `(sort key value, item id)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cursor {
    pub key: String,
    pub id: i64,
}

/// Encode a keyset cursor as URL-safe base64 of `"<key>\x1f<id>"`.
#[must_use]
pub fn encode_cursor(key: &str, id: i64) -> String {
    URL_SAFE_NO_PAD.encode(format!("{key}\u{1f}{id}"))
}

/// Decode a keyset cursor; `None` when malformed.
#[must_use]
pub fn decode_cursor(raw: &str) -> Option<Cursor> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let bytes = URL_SAFE_NO_PAD.decode(trimmed).ok()?;
    let text = String::from_utf8(bytes).ok()?;
    let (key, id) = text.rsplit_once('\u{1f}')?;
    Some(Cursor {
        key: key.to_owned(),
        id: id.parse::<i64>().ok()?,
    })
}

/// Validated query parameters for one library listing request.
#[derive(Debug, Clone)]
pub struct ListParams {
    pub account_id: i64,
    pub sort: SortKey,
    pub order: SortOrder,
    pub unwatched: bool,
    pub genre: Option<String>,
    pub year: Option<i32>,
    pub studio: Option<String>,
    pub person: Option<String>,
    pub tag: Option<String>,
    pub q: Option<String>,
    pub limit: u32,
    pub cursor: Option<Cursor>,
}

/// Default page size for library listings.
pub const DEFAULT_LIMIT: u32 = 48;
/// Maximum page size for library listings.
pub const MAX_LIMIT: u32 = 200;

impl ListParams {
    /// Validate + normalize a [`WatchItemsQuery`] for `account_id`.
    pub fn from_query(account_id: i64, query: &WatchItemsQuery) -> AppResult<Self> {
        let sort = SortKey::parse(query.sort.as_deref())?;
        let order = SortOrder::parse(query.order.as_deref(), sort.default_order())?;
        let limit = crate::http::pagination::clamp_limit(query.limit, DEFAULT_LIMIT, MAX_LIMIT);
        let cursor = match query.cursor.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(raw) => {
                let cursor =
                    decode_cursor(raw).ok_or_else(|| AppError::validation("invalid cursor"))?;
                // The key type must match the requested sort.
                match sort {
                    SortKey::Title => {}
                    _ => {
                        if cursor.key.parse::<i64>().is_err() {
                            return Err(AppError::validation("invalid cursor"));
                        }
                    }
                }
                Some(cursor)
            }
        };
        let clean = |value: &Option<String>| {
            value
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        Ok(Self {
            account_id,
            sort,
            order,
            unwatched: query.unwatched.unwrap_or(false),
            genre: clean(&query.genre),
            year: query.year,
            studio: clean(&query.studio),
            person: clean(&query.person),
            tag: clean(&query.tag),
            q: clean(&query.q),
            limit,
            cursor,
        })
    }
}

#[derive(Debug, Clone)]
enum Bind {
    Int(i64),
    Text(String),
}

/// Build the shared WHERE clause + binds for a listing or count query.
fn build_filters(
    library_id: i64,
    params: &ListParams,
    include_cursor: bool,
) -> (String, Vec<Bind>) {
    let mut clauses: Vec<String> = vec![
        "i.library_id = ?".to_owned(),
        "i.kind IN ('film', 'episode')".to_owned(),
    ];
    let mut binds: Vec<Bind> = vec![Bind::Int(library_id)];
    if params.unwatched {
        clauses.push(
            "NOT EXISTS (SELECT 1 FROM watch_progress wp WHERE wp.account_id = ? AND wp.item_id = i.id AND wp.watched = 1)"
                .to_owned(),
        );
        binds.push(Bind::Int(params.account_id));
    }
    if let Some(genre) = &params.genre {
        clauses.push(
            "EXISTS (SELECT 1 FROM watch_item_genres ig JOIN watch_genres g ON g.id = ig.genre_id WHERE ig.item_id = i.id AND g.name = ?)"
                .to_owned(),
        );
        binds.push(Bind::Text(genre.clone()));
    }
    if let Some(year) = params.year {
        clauses.push("i.year = ?".to_owned());
        binds.push(Bind::Int(i64::from(year)));
    }
    if let Some(studio) = &params.studio {
        clauses.push(
            "EXISTS (SELECT 1 FROM watch_item_studios ist JOIN watch_studios st ON st.id = ist.studio_id WHERE ist.item_id = i.id AND st.name = ?)"
                .to_owned(),
        );
        binds.push(Bind::Text(studio.clone()));
    }
    if let Some(person) = &params.person {
        clauses.push(
            "EXISTS (SELECT 1 FROM watch_item_people ip JOIN watch_people p ON p.id = ip.person_id WHERE ip.item_id = i.id AND p.name = ?)"
                .to_owned(),
        );
        binds.push(Bind::Text(person.clone()));
    }
    if let Some(tag) = &params.tag {
        clauses.push(
            "EXISTS (SELECT 1 FROM watch_item_tags it JOIN watch_tags t ON t.id = it.tag_id WHERE it.item_id = i.id AND t.name = ?)"
                .to_owned(),
        );
        binds.push(Bind::Text(tag.clone()));
    }
    if let Some(q) = &params.q {
        clauses.push(
            "(instr(lower(i.title), lower(?)) > 0 OR instr(lower(COALESCE(i.overview, '')), lower(?)) > 0 OR instr(lower(COALESCE(s.title, '')), lower(?)) > 0)"
                .to_owned(),
        );
        binds.push(Bind::Text(q.clone()));
        binds.push(Bind::Text(q.clone()));
        binds.push(Bind::Text(q.clone()));
    }
    if include_cursor && let Some(cursor) = &params.cursor {
        let expr = params.sort.expr();
        let op = params.order.op();
        let value = match params.sort {
            SortKey::Title => Bind::Text(cursor.key.clone()),
            _ => Bind::Int(cursor.key.parse::<i64>().unwrap_or(0)),
        };
        clauses.push(format!("({expr} {op} ? OR ({expr} = ? AND i.id {op} ?))"));
        binds.push(value.clone());
        binds.push(value);
        binds.push(Bind::Int(cursor.id));
    }
    (clauses.join(" AND "), binds)
}

fn cursor_key_for(sort: SortKey, source: &CardSource) -> String {
    match sort {
        SortKey::Title => source.sort_title.clone(),
        SortKey::Year => i64::from(source.year.unwrap_or(0)).to_string(),
        SortKey::Added => source.added_at.to_string(),
        SortKey::Duration => source.duration_ms.to_string(),
        SortKey::Rating => {
            let milli = (f64::from(source.rating.unwrap_or(0.0)) * 1000.0).round() as i64;
            milli.to_string()
        }
    }
}

/// Result of one listing query.
#[derive(Debug, Clone)]
pub struct ItemsPageData {
    pub sources: Vec<CardSource>,
    pub next_cursor: Option<String>,
    pub total: i64,
}

/// Run the filtered/sorted keyset listing for one library.
pub async fn fetch_items(
    state: &AppState,
    library_id: i64,
    params: &ListParams,
) -> AppResult<ItemsPageData> {
    // Total matching rows (without the cursor predicate).
    let (where_sql, count_binds) = build_filters(library_id, params, false);
    let count_sql = format!(
        "SELECT count(*) AS total FROM watch_items i LEFT JOIN watch_series s ON s.id = i.series_id WHERE {where_sql}"
    );
    let mut count_query = sqlx::query(sqlx::AssertSqlSafe(count_sql));
    for bind in count_binds {
        count_query = match bind {
            Bind::Int(value) => count_query.bind(value),
            Bind::Text(value) => count_query.bind(value),
        };
    }
    let count_row = count_query.fetch_one(state.db.library()).await?;
    let total: i64 = count_row.try_get("total")?;

    let (where_sql, mut binds) = build_filters(library_id, params, true);
    let expr = params.sort.expr();
    let dir = params.order.sql();
    let sql = format!(
        "SELECT {CARD_COLUMNS} FROM watch_items i LEFT JOIN watch_series s ON s.id = i.series_id
         WHERE {where_sql} ORDER BY {expr} {dir}, i.id {dir} LIMIT ?"
    );
    binds.push(Bind::Int(i64::from(params.limit) + 1));
    let mut item_query = sqlx::query(sqlx::AssertSqlSafe(sql));
    for bind in binds {
        item_query = match bind {
            Bind::Int(value) => item_query.bind(value),
            Bind::Text(value) => item_query.bind(value),
        };
    }
    let rows = item_query.fetch_all(state.db.library()).await?;
    let has_more = rows.len() > params.limit as usize;
    let mut sources: Vec<CardSource> = Vec::with_capacity(rows.len().min(params.limit as usize));
    for (index, row) in rows.iter().enumerate() {
        if index >= params.limit as usize {
            break;
        }
        sources.push(card_source_from_row(row)?);
    }
    let next_cursor = if has_more {
        sources
            .last()
            .map(|last| encode_cursor(&cursor_key_for(params.sort, last), last.id))
    } else {
        None
    };
    Ok(ItemsPageData {
        sources,
        next_cursor,
        total,
    })
}

/// Aggregate the filter facets available in a library.
pub async fn facets(state: &AppState, library_id: i64) -> AppResult<WatchFacetsDto> {
    let genres: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT g.name FROM watch_genres g
         JOIN watch_item_genres ig ON ig.genre_id = g.id
         JOIN watch_items i ON i.id = ig.item_id
         WHERE i.library_id = ?1 AND i.kind IN ('film', 'episode')
         ORDER BY g.name COLLATE NOCASE",
    )
    .bind(library_id)
    .fetch_all(state.db.library())
    .await?;
    let years: Vec<i32> = sqlx::query_scalar(
        "SELECT DISTINCT year FROM watch_items
         WHERE library_id = ?1 AND kind IN ('film', 'episode') AND year IS NOT NULL
         ORDER BY year DESC",
    )
    .bind(library_id)
    .fetch_all(state.db.library())
    .await?;
    let studios: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT st.name FROM watch_studios st
         JOIN watch_item_studios ist ON ist.studio_id = st.id
         JOIN watch_items i ON i.id = ist.item_id
         WHERE i.library_id = ?1 AND i.kind IN ('film', 'episode')
         ORDER BY st.name COLLATE NOCASE",
    )
    .bind(library_id)
    .fetch_all(state.db.library())
    .await?;
    let people: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT p.name FROM watch_people p
         JOIN watch_item_people ip ON ip.person_id = p.id
         JOIN watch_items i ON i.id = ip.item_id
         WHERE i.library_id = ?1 AND i.kind IN ('film', 'episode')
         ORDER BY p.name COLLATE NOCASE",
    )
    .bind(library_id)
    .fetch_all(state.db.library())
    .await?;
    let tags: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT t.name FROM watch_tags t
         JOIN watch_item_tags it ON it.tag_id = t.id
         JOIN watch_items i ON i.id = it.item_id
         WHERE i.library_id = ?1 AND i.kind IN ('film', 'episode')
         ORDER BY t.name COLLATE NOCASE",
    )
    .bind(library_id)
    .fetch_all(state.db.library())
    .await?;
    Ok(WatchFacetsDto {
        genres,
        years,
        studios,
        people,
        tags,
    })
}

#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_round_trips_and_rejects_garbage() {
        let encoded = encode_cursor("the matrix", 42);
        let decoded = decode_cursor(&encoded).expect("decode");
        assert_eq!(decoded.key, "the matrix");
        assert_eq!(decoded.id, 42);
        assert!(decode_cursor("").is_none());
        assert!(decode_cursor("not-base64!!").is_none());
        let no_separator = URL_SAFE_NO_PAD.encode("no-separator");
        assert!(decode_cursor(&no_separator).is_none());
        let bad_id = URL_SAFE_NO_PAD.encode("key\u{1f}not-a-number");
        assert!(decode_cursor(&bad_id).is_none());
    }

    #[test]
    fn sort_and_order_parsing() {
        assert_eq!(SortKey::parse(None).expect("default"), SortKey::Title);
        assert_eq!(SortKey::parse(Some("")).expect("blank"), SortKey::Title);
        assert_eq!(SortKey::parse(Some("year")).expect("year"), SortKey::Year);
        assert_eq!(
            SortKey::parse(Some("added")).expect("added"),
            SortKey::Added
        );
        assert_eq!(
            SortKey::parse(Some("duration")).expect("duration"),
            SortKey::Duration
        );
        assert_eq!(
            SortKey::parse(Some("rating")).expect("rating"),
            SortKey::Rating
        );
        assert!(SortKey::parse(Some("bogus")).is_err());

        assert_eq!(
            SortOrder::parse(None, SortKey::Title.default_order()).expect("default"),
            SortOrder::Asc
        );
        assert_eq!(
            SortOrder::parse(None, SortKey::Added.default_order()).expect("default"),
            SortOrder::Desc
        );
        assert_eq!(
            SortOrder::parse(Some("desc"), SortOrder::Asc).expect("desc"),
            SortOrder::Desc
        );
        assert!(SortOrder::parse(Some("sideways"), SortOrder::Asc).is_err());
        assert_eq!(SortKey::Rating.as_str(), "rating");
    }

    #[test]
    fn list_params_validate_cursor_against_sort() {
        let query = WatchItemsQuery {
            sort: Some("title".into()),
            cursor: Some(encode_cursor("test film", 1)),
            ..WatchItemsQuery::default()
        };
        let params = ListParams::from_query(7, &query).expect("title cursor");
        assert_eq!(params.limit, DEFAULT_LIMIT);
        assert_eq!(params.cursor.map(|c| c.id), Some(1));

        let numeric_query = WatchItemsQuery {
            sort: Some("added".into()),
            cursor: Some(encode_cursor("not-a-number", 1)),
            ..WatchItemsQuery::default()
        };
        assert!(ListParams::from_query(7, &numeric_query).is_err());

        let bad_cursor = WatchItemsQuery {
            cursor: Some("garbage".into()),
            ..WatchItemsQuery::default()
        };
        assert!(ListParams::from_query(7, &bad_cursor).is_err());

        let clamped = WatchItemsQuery {
            limit: Some(9999),
            ..WatchItemsQuery::default()
        };
        let params = ListParams::from_query(7, &clamped).expect("clamped");
        assert_eq!(params.limit, MAX_LIMIT);
        let params = ListParams::from_query(
            7,
            &WatchItemsQuery {
                limit: Some(0),
                ..WatchItemsQuery::default()
            },
        )
        .expect("min");
        assert_eq!(params.limit, 1);
    }

    #[test]
    fn cursor_key_matches_sql_expression_shape() {
        let source = CardSource {
            id: 9,
            library_id: 1,
            series_id: None,
            kind: "film".into(),
            title: "Film".into(),
            sort_title: "film".into(),
            year: Some(2020),
            season_number: None,
            episode_number: None,
            overview: None,
            duration_ms: 1500,
            rating: Some(7.5),
            palette_seed: None,
            added_at: 100,
            updated_at: 100,
            series_title: None,
        };
        assert_eq!(cursor_key_for(SortKey::Title, &source), "film");
        assert_eq!(cursor_key_for(SortKey::Year, &source), "2020");
        assert_eq!(cursor_key_for(SortKey::Added, &source), "100");
        assert_eq!(cursor_key_for(SortKey::Duration, &source), "1500");
        assert_eq!(cursor_key_for(SortKey::Rating, &source), "7500");
    }
}
