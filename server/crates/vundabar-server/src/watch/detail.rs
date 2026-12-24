//! Watch item + series detail endpoints:
//! `GET /api/v1/watch/items/{id}` → `WatchItemDetail`,
//! `GET /api/v1/watch/series/{id}` → `WatchSeriesDetail`.
//!
//! Both enforce `read:watch` + library ACL through `watch::access`, resolve
//! metadata/streams/chapters/segments/palette/collections for the account, and
//! batch progress + artwork lookups (no per-row queries).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::Json;
use sqlx::Row;
use vundabar_types::MediaSpace;
use vundabar_types::watch::{
    WatchChapterDto, WatchItemCard, WatchItemDetail, WatchMediaFileDto, WatchSeasonGroup,
    WatchSegmentDto, WatchSeriesDetail, WatchStreamDto,
};
use vundabar_types::CollectionRef;

use crate::auth::extractors::AuthUser;
use crate::error::AppResult;
use crate::state::AppState;
use crate::watch::access::{
    WatchSeriesRow, load_series, require_item_access, require_series_access,
};
use crate::watch::cards::{self, CARD_COLUMNS, CardSource, card_source_from_row};

/// Maximum number of `similar` cards on a series page.
const SIMILAR_LIMIT: usize = 8;

/// `GET /api/v1/watch/items/{id}`
pub async fn get_item(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(item_id): Path<i64>,
) -> AppResult<Json<WatchItemDetail>> {
    let (item, _library) = require_item_access(&state.db, &auth, item_id).await?;
    let account_id = auth.account.id;

    let series_title = match item.series_id {
        Some(series_id) => cards::series_title(&state.db, series_id).await?,
        None => None,
    };
    let source = cards::source_from_item_row(&item, series_title);
    let card = cards::card_for_source(&state, account_id, source).await?;
    let taxonomy = cards::load_item_taxonomy(&state, item.id).await?;

    let series = match item.series_id {
        Some(series_id) => {
            let series_row = load_series(&state.db, series_id).await?;
            Some(cards::series_summary(&state, &series_row).await?)
        }
        None => None,
    };
    let season = match (item.season_id, item.series_id, series.as_ref()) {
        (Some(season_id), Some(series_id), Some(series_summary)) => {
            let row = cards::load_season(&state, season_id, series_id).await?;
            row.map(|row| cards::season_summary(&row, series_summary.poster_url.clone()))
        }
        _ => None,
    };

    let media_file = load_media_file(&state, item.id).await?;
    let (streams, chapters, segments) = match &media_file {
        Some(media) => (
            load_streams(&state, media.id).await?,
            load_chapters(&state, media.id).await?,
            load_segments(&state, media.id).await?,
        ),
        None => (Vec::new(), Vec::new(), Vec::new()),
    };
    let playable = media_file.is_some() && streams.iter().any(|stream| stream.kind == "video");
    let palette = cards::item_palette(&state, item.id, item.series_id).await?;
    let collections =
        crate::collections::collection_refs_for(&state.db, account_id, MediaSpace::Watch, item.id)
            .await?;
    let next_episode = match (
        item.kind.as_str(),
        item.series_id,
        item.season_number,
        item.episode_number,
    ) {
        ("episode", Some(series_id), Some(season_number), Some(episode_number)) => {
            cards::next_episode_after(
                &state,
                account_id,
                series_id,
                season_number,
                episode_number,
            )
            .await?
        }
        _ => None,
    };

    Ok(Json(WatchItemDetail {
        item: card,
        overview: item.overview.clone(),
        rating: item.rating,
        genres: taxonomy.genres,
        tags: taxonomy.tags,
        studios: taxonomy.studios,
        people: taxonomy.people,
        series,
        season,
        media_file,
        streams,
        chapters,
        segments,
        palette,
        collections,
        playable,
        next_episode,
    }))
}

async fn load_media_file(
    state: &AppState,
    item_id: i64,
) -> AppResult<Option<WatchMediaFileDto>> {
    let row = sqlx::query(
        "SELECT id, container, duration_ms, width, height, video_codec, audio_codec, fs_size, label
         FROM watch_media_files WHERE item_id = ?1 ORDER BY id LIMIT 1",
    )
    .bind(item_id)
    .fetch_optional(state.db.library())
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    Ok(Some(WatchMediaFileDto {
        id: row.try_get("id")?,
        container: row.try_get("container")?,
        duration_ms: row.try_get("duration_ms")?,
        width: row.try_get("width")?,
        height: row.try_get("height")?,
        video_codec: row.try_get("video_codec")?,
        audio_codec: row.try_get("audio_codec")?,
        size_bytes: row.try_get("fs_size")?,
        label: row.try_get("label")?,
    }))
}

async fn load_streams(state: &AppState, media_file_id: i64) -> AppResult<Vec<WatchStreamDto>> {
    let rows = sqlx::query(
        "SELECT stream_index, kind, codec, profile, language, title, width, height, channels,
                bitrate, level, is_default, is_forced, is_external, hdr_format
         FROM watch_streams WHERE media_file_id = ?1 ORDER BY stream_index",
    )
    .bind(media_file_id)
    .fetch_all(state.db.library())
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        out.push(WatchStreamDto {
            index: row.try_get("stream_index")?,
            kind: row.try_get("kind")?,
            codec: row.try_get("codec")?,
            profile: row.try_get("profile")?,
            language: row.try_get("language")?,
            title: row.try_get("title")?,
            width: row.try_get("width")?,
            height: row.try_get("height")?,
            channels: row.try_get("channels")?,
            bitrate: row.try_get("bitrate")?,
            level: row.try_get("level")?,
            is_default: row.try_get::<i64, _>("is_default")? != 0,
            is_forced: row.try_get::<i64, _>("is_forced")? != 0,
            is_external: row.try_get::<i64, _>("is_external")? != 0,
            hdr_format: row.try_get("hdr_format")?,
        });
    }
    Ok(out)
}

async fn load_chapters(state: &AppState, media_file_id: i64) -> AppResult<Vec<WatchChapterDto>> {
    let rows = sqlx::query(
        "SELECT start_ms, end_ms, title FROM watch_chapters WHERE media_file_id = ?1 ORDER BY start_ms, id",
    )
    .bind(media_file_id)
    .fetch_all(state.db.library())
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        out.push(WatchChapterDto {
            start_ms: row.try_get("start_ms")?,
            end_ms: row.try_get("end_ms")?,
            title: row.try_get("title")?,
        });
    }
    Ok(out)
}

async fn load_segments(state: &AppState, media_file_id: i64) -> AppResult<Vec<WatchSegmentDto>> {
    let rows = sqlx::query(
        "SELECT kind, start_ms, end_ms, source FROM watch_segments WHERE media_file_id = ?1 ORDER BY start_ms, id",
    )
    .bind(media_file_id)
    .fetch_all(state.db.library())
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        out.push(WatchSegmentDto {
            kind: row.try_get("kind")?,
            start_ms: row.try_get("start_ms")?,
            end_ms: row.try_get("end_ms")?,
            source: row.try_get("source")?,
        });
    }
    Ok(out)
}

async fn load_series_episodes(state: &AppState, series_id: i64) -> AppResult<Vec<CardSource>> {
    let sql = format!(
        "SELECT {CARD_COLUMNS} FROM watch_items i LEFT JOIN watch_series s ON s.id = i.series_id
         WHERE i.series_id = ?1 AND i.kind = 'episode'
         ORDER BY i.season_number, i.episode_number, i.id"
    );
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(series_id)
        .fetch_all(state.db.library())
        .await?;
    rows.iter().map(card_source_from_row).collect()
}

/// `GET /api/v1/watch/series/{id}`
pub async fn get_series(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(series_id): Path<i64>,
) -> AppResult<Json<WatchSeriesDetail>> {
    let (series_row, _library) = require_series_access(&state.db, &auth, series_id).await?;
    let account_id = auth.account.id;

    let summary = cards::series_summary(&state, &series_row).await?;
    let season_rows = cards::load_seasons(&state, series_id).await?;
    let sources = load_series_episodes(&state, series_id).await?;
    let episode_ids: Vec<i64> = sources.iter().map(|source| source.id).collect();
    let progress = cards::load_progress_dtos(&state, account_id, &episode_ids).await?;
    let cards = cards::cards_for_sources(&state, account_id, &sources).await?;
    let next_up =
        cards::pick_next_up(&sources, &progress).and_then(|index| cards.get(index).cloned());

    let poster_url = summary.poster_url.clone();
    let mut groups: Vec<WatchSeasonGroup> = season_rows
        .iter()
        .map(|row| WatchSeasonGroup {
            season: cards::season_summary(row, poster_url.clone()),
            episodes: Vec::new(),
        })
        .collect();
    let group_index: HashMap<i32, usize> = groups
        .iter()
        .enumerate()
        .map(|(index, group)| (group.season.season_number, index))
        .collect();
    for (card, source) in cards.iter().zip(sources.iter()) {
        let season_number = source.season_number.unwrap_or(1);
        if let Some(&index) = group_index.get(&season_number) {
            groups[index].episodes.push(card.clone());
        }
    }

    let palette = cards::series_palette(&state, series_id).await?;
    let favorite = cards::is_series_favorite(&state, account_id, series_id).await?;
    let similar = similar_items(&state, account_id, &series_row).await?;
    let collections = series_collections(&state, account_id, &episode_ids).await?;

    Ok(Json(WatchSeriesDetail {
        series: summary,
        seasons: groups,
        palette,
        favorite,
        next_up,
        similar,
        collections,
    }))
}

/// Similar titles: other films/episodes in the same library that share a genre
/// with this series (one card per other series / film), then filled up with
/// the library's most recent other titles. Never includes this series.
async fn similar_items(
    state: &AppState,
    account_id: i64,
    series: &WatchSeriesRow,
) -> AppResult<Vec<WatchItemCard>> {
    let sql = format!(
        "SELECT {CARD_COLUMNS} FROM watch_items i LEFT JOIN watch_series s ON s.id = i.series_id
         WHERE i.library_id = ?1 AND i.kind IN ('film', 'episode')
           AND (i.series_id IS NULL OR i.series_id != ?2)
           AND EXISTS (
                SELECT 1 FROM watch_item_genres ig
                WHERE ig.item_id = i.id AND ig.genre_id IN (
                    SELECT ig2.genre_id FROM watch_item_genres ig2
                    JOIN watch_items si ON si.id = ig2.item_id
                    WHERE si.series_id = ?2
                )
           )
         ORDER BY COALESCE(i.rating, 0) DESC, i.added_at DESC, i.id DESC
         LIMIT 32"
    );
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(series.library_id)
        .bind(series.id)
        .fetch_all(state.db.library())
        .await?;
    let candidates: Vec<CardSource> = rows
        .iter()
        .map(card_source_from_row)
        .collect::<AppResult<Vec<_>>>()?;

    let key_for = |source: &CardSource| source.series_id.map_or(-source.id, |series_id| series_id);
    let mut picked: Vec<CardSource> = Vec::new();
    let mut seen: HashSet<i64> = HashSet::new();
    for source in candidates {
        if picked.len() >= SIMILAR_LIMIT {
            break;
        }
        if seen.insert(key_for(&source)) {
            picked.push(source);
        }
    }
    if picked.len() < SIMILAR_LIMIT {
        let fallback_sql = format!(
            "SELECT {CARD_COLUMNS} FROM watch_items i LEFT JOIN watch_series s ON s.id = i.series_id
             WHERE i.library_id = ?1 AND i.kind IN ('film', 'episode')
               AND (i.series_id IS NULL OR i.series_id != ?2)
             ORDER BY i.added_at DESC, i.id DESC LIMIT 24"
        );
        let fallback_rows = sqlx::query(sqlx::AssertSqlSafe(fallback_sql))
            .bind(series.library_id)
            .bind(series.id)
            .fetch_all(state.db.library())
            .await?;
        for row in &fallback_rows {
            if picked.len() >= SIMILAR_LIMIT {
                break;
            }
            let source = card_source_from_row(row)?;
            if seen.insert(key_for(&source)) {
                picked.push(source);
            }
        }
    }
    cards::cards_for_sources(state, account_id, &picked).await
}

/// Collections that contain any episode of this series (collections store item
/// ids; a series page shows the union so adding episodes updates it).
async fn series_collections(
    state: &AppState,
    account_id: i64,
    episode_ids: &[i64],
) -> AppResult<Vec<CollectionRef>> {
    if episode_ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut placeholders = String::new();
    for index in 0..episode_ids.len() {
        if index > 0 {
            placeholders.push(',');
        }
        placeholders.push('?');
    }
    let sql = format!(
        "SELECT DISTINCT c.id, c.name FROM collections c
         JOIN collection_items ci ON ci.collection_id = c.id
         WHERE c.account_id = ? AND c.space = 'watch' AND ci.entry_id IN ({placeholders})
         ORDER BY c.name COLLATE NOCASE"
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(account_id);
    for id in episode_ids {
        query = query.bind(*id);
    }
    let rows = query.fetch_all(state.db.library()).await?;
    rows.iter()
        .map(|row| {
            Ok(CollectionRef {
                id: row.try_get("id")?,
                name: row.try_get("name")?,
            })
        })
        .collect()
}
