//! Listen-space search backed by `listen_tracks_fts` (FTS5 external-content
//! index maintained by the `listen_tracks_*` triggers).
//!
//! The Listen space always runs through this FTS path (not the in-memory
//! `nucleo` catalog), so `SearchResponse.mode` is `fts` with
//! `fallback: false`: it is the primary engine for Listen, not a degradation.
//! Every free-text token is quoted and ANDed (`fts_expression`), `@tag` /
//! `!@tag` filters use `listen_tags` + `listen_track_tags`, `@<Library>` /
//! `!@<Library>` and ACL scoping come from the shared [`LibraryScope`], and a
//! corrupt/missing FTS table retries the same tokens as literal `LIKE`
//! predicates. Hits are `kind: "track"` with route `/listen/track/{id}`,
//! subtitle = artist name, overview = album title and the album cover URL when
//! `media.db:artwork_cache` has a `listen_album` cover row.

use std::collections::HashSet;

use sqlx::Row;
use vundabar_types::{MediaSpace, ParsedQuery, SearchHit};

use crate::db::Db;
use crate::error::AppResult;

use super::LibraryScope;
use super::fts::{
    ResolvedTags, TAG_ONLY_SCORE, TEXT_MATCH_SCORE, TagTables, fts_expression, is_fts_query_error,
    like_fetch_limit, like_score, limit_i64, push_like_all, push_tag_filters,
};
use super::sql::SqlBuilder;

const LISTEN_TAGS: TagTables = TagTables {
    links: "listen_track_tags",
    entry_column: "track_id",
};

const LISTEN_TRACK_COLUMNS: &str = "t.id, t.library_id, t.album_id, t.title, t.sort_title, \
     coalesce(t.artist_name, 'Unknown Artist') AS artist_name, \
     coalesce(t.album_title, a.title) AS album_title, t.year, t.overview, \
     coalesce(t.palette_seed, a.palette_seed) AS palette_seed, l.name AS library_name";

const LISTEN_FROM: &str = "FROM listen_tracks t
     JOIN libraries l ON l.id = t.library_id AND l.space = 'listen'
     LEFT JOIN listen_albums a ON a.id = t.album_id";

struct ListenHitRow {
    id: i64,
    album_id: Option<i64>,
    title: String,
    sort_key: String,
    artist_name: String,
    album_title: Option<String>,
    year: Option<i32>,
    overview: Option<String>,
    palette_seed: Option<u32>,
    library_id: i64,
    library_name: String,
}

fn parse_row(row: &sqlx::sqlite::SqliteRow) -> Result<ListenHitRow, sqlx::Error> {
    Ok(ListenHitRow {
        id: row.try_get("id")?,
        album_id: row.try_get("album_id")?,
        title: row.try_get("title")?,
        sort_key: row.try_get::<String, _>("sort_title")?.to_lowercase(),
        artist_name: row.try_get("artist_name")?,
        album_title: row.try_get("album_title")?,
        year: row.try_get("year")?,
        overview: row.try_get("overview")?,
        palette_seed: row
            .try_get::<Option<i64>, _>("palette_seed")?
            .and_then(|seed| u32::try_from(seed).ok()),
        library_id: row.try_get("library_id")?,
        library_name: row.try_get("library_name")?,
    })
}

enum TextMode<'a> {
    Fts(&'a [String]),
    Like(&'a [String]),
    TagOnly,
}

async fn fetch_tracks(
    db: &Db,
    allowed: &[i64],
    tags: &ResolvedTags,
    mode: TextMode<'_>,
    fetch_limit: usize,
) -> Result<Vec<ListenHitRow>, sqlx::Error> {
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
                "SELECT {LISTEN_TRACK_COLUMNS} {LISTEN_FROM}
                 JOIN (SELECT rowid AS rid, bm25(listen_tracks_fts, 10.0, 5.0, 4.0, 3.0, 1.0) AS rank
                       FROM listen_tracks_fts WHERE listen_tracks_fts MATCH {match_ph}) f
                      ON f.rid = t.id
                 WHERE t.library_id IN ({in_ph})"
            ));
            push_tag_filters(&mut sql, "t.id", &LISTEN_TAGS, tags);
            let limit_ph = sql.bind_int(limit_i64(fetch_limit));
            sql.push(&format!(
                " ORDER BY f.rank ASC, t.sort_title COLLATE NOCASE ASC, t.id ASC LIMIT {limit_ph}"
            ));
        }
        TextMode::Like(tokens) => {
            let in_ph = sql.bind_int_list(allowed);
            sql.push(&format!(
                "SELECT {LISTEN_TRACK_COLUMNS} {LISTEN_FROM} WHERE t.library_id IN ({in_ph}) AND ("
            ));
            push_like_all(
                &mut sql,
                tokens,
                &["t.title", "t.artist_name", "t.album_title", "a.title"],
            );
            sql.push(")");
            push_tag_filters(&mut sql, "t.id", &LISTEN_TAGS, tags);
            let limit_ph = sql.bind_int(limit_i64(fetch_limit));
            sql.push(&format!(
                " ORDER BY t.sort_title COLLATE NOCASE ASC, t.id ASC LIMIT {limit_ph}"
            ));
        }
        TextMode::TagOnly => {
            let in_ph = sql.bind_int_list(allowed);
            sql.push(&format!(
                "SELECT {LISTEN_TRACK_COLUMNS} {LISTEN_FROM} WHERE t.library_id IN ({in_ph})"
            ));
            push_tag_filters(&mut sql, "t.id", &LISTEN_TAGS, tags);
            let limit_ph = sql.bind_int(limit_i64(fetch_limit));
            sql.push(&format!(
                " ORDER BY t.sort_title COLLATE NOCASE ASC, t.id ASC LIMIT {limit_ph}"
            ));
        }
    }
    let rows = sql.into_query().fetch_all(db.library()).await?;
    rows.iter().map(parse_row).collect()
}

/// Run the Listen-space FTS/LIKE/tag search. Caller (`search_fts`) has already
/// handled ACL scope resolution and empty-query short-circuiting.
pub(super) async fn search_listen(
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
    let mut rows: Vec<(ListenHitRow, f32)> = Vec::new();
    if has_text {
        match fetch_tracks(db, allowed, tags, TextMode::Fts(tokens), limit).await {
            Ok(found) => {
                rows.extend(found.into_iter().map(|row| (row, TEXT_MATCH_SCORE)));
            }
            Err(err) if is_fts_query_error(&err) => {
                let fetch_limit = like_fetch_limit(limit);
                let found =
                    fetch_tracks(db, allowed, tags, TextMode::Like(tokens), fetch_limit).await?;
                for row in found {
                    let score = like_score(tokens, &row.title, Some(&row.artist_name));
                    rows.push((row, score));
                }
            }
            Err(err) => return Err(err.into()),
        }
    } else if has_tag_include || scope.filtered {
        let found = fetch_tracks(db, allowed, tags, TextMode::TagOnly, limit).await?;
        rows.extend(found.into_iter().map(|row| (row, TAG_ONLY_SCORE)));
    }
    rows.sort_by(|(row_a, score_a), (row_b, score_b)| {
        score_b
            .total_cmp(score_a)
            .then_with(|| row_a.sort_key.cmp(&row_b.sort_key))
            .then_with(|| row_a.id.cmp(&row_b.id))
    });
    rows.truncate(limit);
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let covered = load_cover_album_ids(db).await?;
    let matched_tags = parsed.include_tags.as_slice();
    Ok(rows
        .into_iter()
        .map(|(row, score)| {
            let poster_url = row
                .album_id
                .filter(|album_id| covered.contains(album_id))
                .map(|album_id| format!("/api/v1/listen/artwork/albums/{album_id}/cover"));
            SearchHit {
                space: MediaSpace::Listen,
                entry_id: row.id,
                kind: "track".to_owned(),
                title: row.title,
                subtitle: Some(row.artist_name),
                year: row.year,
                overview: row.overview.or(row.album_title),
                poster_url,
                palette_seed: row.palette_seed,
                library_id: row.library_id,
                library_name: row.library_name,
                route: format!("/listen/track/{}", row.id),
                score,
                matched_tags: matched_tags.to_vec(),
            }
        })
        .collect())
}

async fn load_cover_album_ids(db: &Db) -> AppResult<HashSet<i64>> {
    let rows = sqlx::query(
        "SELECT entry_id FROM artwork_cache WHERE space = 'listen' AND entry_kind = 'listen_album' AND kind = 'cover'",
    )
    .fetch_all(db.media())
    .await?;
    let mut covered = HashSet::new();
    for row in rows {
        covered.insert(row.try_get::<i64, _>("entry_id")?);
    }
    Ok(covered)
}
