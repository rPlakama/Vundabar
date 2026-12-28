//! Shared Watch catalog loaders: batch item cards (progress, favorites,
//! artwork URLs), series/season summaries, next-up selection and artwork
//! indices. Every helper batches its SQLite lookups (one `IN (...)` query per
//! concern) so listing/home/detail handlers stay N+1-free.

use std::collections::{HashMap, HashSet};

use sqlx::Row;
use vundabar_types::PaletteScheme;
use vundabar_types::watch::{
    PersonCredit, WatchItemCard, WatchItemKind, WatchProgressDto, WatchSeasonSummary,
    WatchSeriesSummary,
};

use crate::db::Db;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::watch::access::{WatchItemRow, WatchSeriesRow};
use crate::watch::artwork_store::{self, ArtworkKind, SERIES_KIND};

/// Outcome of one artwork batch lookup: content hashes of entries that have a
/// cached poster / backdrop. URL builders fall back from an item to its series
/// and include `?v=<hash12>` so metadata updates bust browser caches immediately.
#[derive(Debug, Default, Clone)]
pub struct ArtworkIndex {
    pub item_poster: HashMap<i64, String>,
    pub item_backdrop: HashMap<i64, String>,
    pub series_poster: HashMap<i64, String>,
    pub series_backdrop: HashMap<i64, String>,
}

impl ArtworkIndex {
    /// Poster URL for an item: own poster, else its series poster — always
    /// addressed through the item id so `/artwork/{item_id}/poster` resolves
    /// the item and falls back to its series artwork (no id collision between
    /// an episode and an unrelated series/film).
    #[must_use]
    pub fn item_poster_url(&self, item_id: i64, series_id: Option<i64>) -> Option<String> {
        let hash = self
            .item_poster
            .get(&item_id)
            .or_else(|| series_id.and_then(|sid| self.series_poster.get(&sid)))?;
        Some(artwork_store::watch_artwork_url_versioned(
            item_id,
            ArtworkKind::Poster,
            hash,
        ))
    }

    /// Backdrop URL for an item: own backdrop, else its series backdrop.
    #[must_use]
    pub fn item_backdrop_url(&self, item_id: i64, series_id: Option<i64>) -> Option<String> {
        let hash = self
            .item_backdrop
            .get(&item_id)
            .or_else(|| series_id.and_then(|sid| self.series_backdrop.get(&sid)))?;
        Some(artwork_store::watch_artwork_url_versioned(
            item_id,
            ArtworkKind::Backdrop,
            hash,
        ))
    }

    /// Poster URL for a series (explicit series route; never shadowed by an
    /// item id).
    #[must_use]
    pub fn series_poster_url(&self, series_id: i64) -> Option<String> {
        let hash = self.series_poster.get(&series_id)?;
        Some(artwork_store::watch_series_artwork_url_versioned(
            series_id,
            ArtworkKind::Poster,
            hash,
        ))
    }

    /// Backdrop URL for a series.
    #[must_use]
    pub fn series_backdrop_url(&self, series_id: i64) -> Option<String> {
        let hash = self.series_backdrop.get(&series_id)?;
        Some(artwork_store::watch_series_artwork_url_versioned(
            series_id,
            ArtworkKind::Backdrop,
            hash,
        ))
    }
}

/// Item columns selected by [`CARD_COLUMNS`]; `i` is `watch_items`, `s` is
/// `LEFT JOIN watch_series`.
pub const CARD_COLUMNS: &str = "i.id, i.library_id, i.series_id, i.kind, i.title, i.sort_title, i.year, i.season_number, i.episode_number, i.overview, i.duration_ms, i.rating, i.palette_seed, i.added_at, i.updated_at, s.title AS series_title";

/// One row of the card projection before batching.
#[derive(Debug, Clone)]
pub struct CardSource {
    pub id: i64,
    pub library_id: i64,
    pub series_id: Option<i64>,
    pub kind: String,
    pub title: String,
    pub sort_title: String,
    pub year: Option<i32>,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
    pub overview: Option<String>,
    pub duration_ms: i64,
    pub rating: Option<f32>,
    pub palette_seed: Option<u32>,
    pub added_at: i64,
    pub updated_at: i64,
    pub series_title: Option<String>,
}

/// Parse a row selected with [`CARD_COLUMNS`].
pub fn card_source_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<CardSource> {
    Ok(CardSource {
        id: row.try_get("id")?,
        library_id: row.try_get("library_id")?,
        series_id: row.try_get("series_id")?,
        kind: row.try_get("kind")?,
        title: row.try_get("title")?,
        sort_title: row.try_get("sort_title")?,
        year: row.try_get("year")?,
        season_number: row.try_get("season_number")?,
        episode_number: row.try_get("episode_number")?,
        overview: row.try_get("overview")?,
        duration_ms: row.try_get("duration_ms")?,
        rating: row.try_get::<Option<f64>, _>("rating")?.map(|v| v as f32),
        palette_seed: row
            .try_get::<Option<i64>, _>("palette_seed")?
            .map(|v| v as u32),
        added_at: row.try_get("added_at")?,
        updated_at: row.try_get("updated_at")?,
        series_title: row.try_get("series_title")?,
    })
}

/// Build a [`CardSource`] from an access-layer item row + its series title.
#[must_use]
pub fn source_from_item_row(row: &WatchItemRow, series_title: Option<String>) -> CardSource {
    CardSource {
        id: row.id,
        library_id: row.library_id,
        series_id: row.series_id,
        kind: row.kind.clone(),
        title: row.title.clone(),
        sort_title: row.sort_title.clone(),
        year: row.year,
        season_number: row.season_number,
        episode_number: row.episode_number,
        overview: row.overview.clone(),
        duration_ms: row.duration_ms,
        rating: row.rating,
        palette_seed: row.palette_seed,
        added_at: row.added_at,
        updated_at: row.updated_at,
        series_title,
    }
}

fn placeholders(count: usize) -> String {
    let mut out = String::with_capacity(count * 2);
    for index in 0..count {
        if index > 0 {
            out.push(',');
        }
        out.push('?');
    }
    out
}

/// Completion percentage (0..=100) for a progress row.
#[must_use]
pub fn progress_pct(progress: &WatchProgressDto) -> f64 {
    if progress.watched {
        return 100.0;
    }
    if progress.duration_ms > 0 {
        ((progress.position_ms as f64 / progress.duration_ms as f64) * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    }
}

/// Batch-load progress rows for `item_ids` (keyed by item id).
pub async fn load_progress_dtos(
    state: &AppState,
    account_id: i64,
    item_ids: &[i64],
) -> AppResult<HashMap<i64, WatchProgressDto>> {
    let mut map = HashMap::new();
    if item_ids.is_empty() {
        return Ok(map);
    }
    let sql = format!(
        "SELECT item_id, position_ms, duration_ms, watched, updated_at FROM watch_progress
         WHERE account_id = ? AND item_id IN ({})",
        placeholders(item_ids.len())
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(account_id);
    for id in item_ids {
        query = query.bind(*id);
    }
    let rows = query.fetch_all(state.db.library()).await?;
    for row in rows {
        let item_id: i64 = row.try_get("item_id")?;
        let watched: i64 = row.try_get("watched")?;
        map.insert(
            item_id,
            WatchProgressDto {
                position_ms: row.try_get("position_ms")?,
                duration_ms: row.try_get("duration_ms")?,
                watched: watched != 0,
                updated_at: row.try_get("updated_at")?,
            },
        );
    }
    Ok(map)
}

/// Batch-load the account's favorited item ids among `item_ids`.
pub async fn load_item_favorites(
    state: &AppState,
    account_id: i64,
    item_ids: &[i64],
) -> AppResult<HashSet<i64>> {
    let mut set = HashSet::new();
    if item_ids.is_empty() {
        return Ok(set);
    }
    let sql = format!(
        "SELECT entry_id FROM likes WHERE account_id = ? AND space = 'watch' AND entry_id IN ({})",
        placeholders(item_ids.len())
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(account_id);
    for id in item_ids {
        query = query.bind(*id);
    }
    for row in query.fetch_all(state.db.library()).await? {
        set.insert(row.try_get::<i64, _>("entry_id")?);
    }
    Ok(set)
}

/// Batch-load which entries have poster/backdrop rows in `media.db:artwork_cache`.
pub async fn load_artwork_index(
    state: &AppState,
    item_ids: &[i64],
    series_ids: &[i64],
) -> AppResult<ArtworkIndex> {
    let mut ids: Vec<i64> = item_ids.iter().chain(series_ids.iter()).copied().collect();
    ids.sort_unstable();
    ids.dedup();
    let mut index = ArtworkIndex::default();
    if ids.is_empty() {
        return Ok(index);
    }
    let sql = format!(
        "SELECT entry_kind, entry_id, kind, content_hash FROM artwork_cache
         WHERE space = 'watch' AND kind IN ('poster', 'backdrop') AND entry_id IN ({})",
        placeholders(ids.len())
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
    for id in &ids {
        query = query.bind(*id);
    }
    for row in query.fetch_all(state.db.media()).await? {
        let entry_kind: String = row.try_get("entry_kind")?;
        let entry_id: i64 = row.try_get("entry_id")?;
        let kind: String = row.try_get("kind")?;
        let content_hash: String = row.try_get("content_hash")?;
        match (entry_kind.as_str(), kind.as_str()) {
            ("watch_item", "poster") => {
                index.item_poster.insert(entry_id, content_hash);
            }
            ("watch_item", "backdrop") => {
                index.item_backdrop.insert(entry_id, content_hash);
            }
            ("watch_series", "poster") => {
                index.series_poster.insert(entry_id, content_hash);
            }
            ("watch_series", "backdrop") => {
                index.series_backdrop.insert(entry_id, content_hash);
            }
            _ => {}
        }
    }
    Ok(index)
}

/// Batch artwork lookup for one series.
pub async fn series_artwork_index(state: &AppState, series_id: i64) -> AppResult<ArtworkIndex> {
    load_artwork_index(state, &[], &[series_id]).await
}

fn item_kind_from_str(raw: &str) -> WatchItemKind {
    match raw {
        "episode" => WatchItemKind::Episode,
        "extra" => WatchItemKind::Extra,
        _ => WatchItemKind::Film,
    }
}

/// Convert card sources into [`WatchItemCard`]s with batched progress,
/// favorites and artwork URLs (4 queries total regardless of row count).
pub async fn cards_for_sources(
    state: &AppState,
    account_id: i64,
    sources: &[CardSource],
) -> AppResult<Vec<WatchItemCard>> {
    if sources.is_empty() {
        return Ok(Vec::new());
    }
    let item_ids: Vec<i64> = sources.iter().map(|s| s.id).collect();
    let series_ids: Vec<i64> = sources
        .iter()
        .filter_map(|s| s.series_id)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let progress = load_progress_dtos(state, account_id, &item_ids).await?;
    let favorites = load_item_favorites(state, account_id, &item_ids).await?;
    let artwork = load_artwork_index(state, &item_ids, &series_ids).await?;
    let mut cards = Vec::with_capacity(sources.len());
    for source in sources {
        let progress_row = progress.get(&source.id).cloned();
        let progress_pct = progress_row.as_ref().map(progress_pct).unwrap_or(0.0);
        let is_episode = source.kind == "episode";
        let subtitle = if is_episode {
            source.series_title.clone()
        } else {
            None
        };
        cards.push(WatchItemCard {
            id: source.id,
            library_id: source.library_id,
            series_id: source.series_id,
            kind: item_kind_from_str(&source.kind),
            title: source.title.clone(),
            subtitle,
            year: source.year,
            season_number: source.season_number,
            episode_number: source.episode_number,
            duration_ms: source.duration_ms,
            overview: source.overview.clone(),
            palette_seed: source.palette_seed,
            poster_url: artwork.item_poster_url(source.id, source.series_id),
            backdrop_url: artwork.item_backdrop_url(source.id, source.series_id),
            added_at: source.added_at,
            progress: progress_row,
            favorite: favorites.contains(&source.id),
            progress_pct,
        });
    }
    Ok(cards)
}

/// Load one item's card in isolation (detail route).
pub async fn card_for_source(
    state: &AppState,
    account_id: i64,
    source: CardSource,
) -> AppResult<WatchItemCard> {
    let mut cards = cards_for_sources(state, account_id, &[source]).await?;
    cards
        .pop()
        .ok_or_else(|| AppError::internal("card builder returned no rows"))
}

/// Raw `watch_seasons` row.
#[derive(Debug, Clone)]
pub struct SeasonRow {
    pub id: i64,
    pub series_id: i64,
    pub season_number: i32,
    pub title: String,
    pub overview: Option<String>,
}

fn season_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<SeasonRow> {
    Ok(SeasonRow {
        id: row.try_get("id")?,
        series_id: row.try_get("series_id")?,
        season_number: row.try_get("season_number")?,
        title: row.try_get("title")?,
        overview: row.try_get("overview")?,
    })
}

/// All seasons of a series ordered by season number.
pub async fn load_seasons(state: &AppState, series_id: i64) -> AppResult<Vec<SeasonRow>> {
    let rows = sqlx::query(
        "SELECT id, series_id, season_number, title, overview FROM watch_seasons
         WHERE series_id = ?1 ORDER BY season_number, id",
    )
    .bind(series_id)
    .fetch_all(state.db.library())
    .await?;
    rows.iter().map(season_from_row).collect()
}

/// One season by id (if it exists and belongs to `series_id`).
pub async fn load_season(
    state: &AppState,
    season_id: i64,
    series_id: i64,
) -> AppResult<Option<SeasonRow>> {
    let row = sqlx::query(
        "SELECT id, series_id, season_number, title, overview FROM watch_seasons
         WHERE id = ?1 AND series_id = ?2",
    )
    .bind(season_id)
    .bind(series_id)
    .fetch_optional(state.db.library())
    .await?;
    match row {
        Some(row) => Ok(Some(season_from_row(&row)?)),
        None => Ok(None),
    }
}

/// Build a [`WatchSeasonSummary`] from a season row + series artwork URLs.
#[must_use]
pub fn season_summary(row: &SeasonRow, poster_url: Option<String>) -> WatchSeasonSummary {
    WatchSeasonSummary {
        id: row.id,
        series_id: row.series_id,
        season_number: row.season_number,
        title: row.title.clone(),
        overview: row.overview.clone(),
        poster_url,
    }
}

/// Build the series summary (counts + artwork URLs + palette seed).
pub async fn series_summary(
    state: &AppState,
    series: &WatchSeriesRow,
) -> AppResult<WatchSeriesSummary> {
    let season_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM watch_seasons WHERE series_id = ?1")
            .bind(series.id)
            .fetch_one(state.db.library())
            .await?;
    let episode_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM watch_items WHERE series_id = ?1 AND kind = 'episode'",
    )
    .bind(series.id)
    .fetch_one(state.db.library())
    .await?;
    let artwork = series_artwork_index(state, series.id).await?;
    Ok(WatchSeriesSummary {
        id: series.id,
        library_id: series.library_id,
        title: series.title.clone(),
        sort_title: series.sort_title.clone(),
        year: series.year,
        overview: series.overview.clone(),
        rating: series.rating,
        poster_url: artwork.series_poster_url(series.id),
        backdrop_url: artwork.series_backdrop_url(series.id),
        palette_seed: series.palette_seed,
        season_count,
        episode_count,
        added_at: series.added_at,
        updated_at: series.updated_at,
    })
}

/// Series favorite key in `library.db:likes`: negative so it can never collide
/// with a positive item id (item favorites keep `entry_id = item_id`).
#[must_use]
pub fn series_favorite_key(series_id: i64) -> i64 {
    -series_id
}

/// Whether the account favorited a series.
pub async fn is_series_favorite(
    state: &AppState,
    account_id: i64,
    series_id: i64,
) -> AppResult<bool> {
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM likes WHERE account_id = ?1 AND space = 'watch' AND entry_id = ?2",
    )
    .bind(account_id)
    .bind(series_favorite_key(series_id))
    .fetch_one(state.db.library())
    .await?;
    Ok(count > 0)
}

/// Pick the "next up" episode index for one series from its (season, episode)
/// ordered episodes and the account's progress map.
///
/// Rule: let `last` be the most advanced episode with any progress (watched or
/// in-progress); choose the first unwatched episode after `last`, falling back
/// to the first unwatched episode anywhere. `None` when the series has no
/// progress or nothing is left to watch.
#[must_use]
pub fn pick_next_up(
    episodes: &[CardSource],
    progress: &HashMap<i64, WatchProgressDto>,
) -> Option<usize> {
    let has_progress = |source: &CardSource| {
        progress
            .get(&source.id)
            .is_some_and(|p| p.watched || p.position_ms > 0)
    };
    let key = |source: &CardSource| {
        (
            source.season_number.unwrap_or(1),
            source.episode_number.unwrap_or(0),
        )
    };
    let last_key = episodes
        .iter()
        .filter(|source| has_progress(source))
        .map(key)
        .max()?;
    let watched = |source: &CardSource| progress.get(&source.id).is_some_and(|p| p.watched);
    let mut fallback = None;
    for (index, episode) in episodes.iter().enumerate() {
        if watched(episode) {
            continue;
        }
        if key(episode) > last_key {
            return Some(index);
        }
        if fallback.is_none() {
            fallback = Some(index);
        }
    }
    fallback
}

/// Previous and next episodes relative to `(season, episode)` in a series.
/// Fetches the series episodes once (no extra query):
/// - `previous`: immediately preceding episode in `(season, episode, id)` order.
/// - `next`: first unwatched episode after `(season, episode)`, falling back
///   to the immediate next episode when all remaining episodes are watched.
pub async fn adjacent_episodes(
    state: &AppState,
    account_id: i64,
    series_id: i64,
    season_number: i32,
    episode_number: i32,
) -> AppResult<(Option<WatchItemCard>, Option<WatchItemCard>)> {
    let sql = format!(
        "SELECT {CARD_COLUMNS} FROM watch_items i
         LEFT JOIN watch_series s ON s.id = i.series_id
         WHERE i.series_id = ?1 AND i.kind = 'episode'
         ORDER BY i.season_number, i.episode_number, i.id"
    );
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(series_id)
        .fetch_all(state.db.library())
        .await?;
    let sources: Vec<CardSource> = rows
        .iter()
        .map(card_source_from_row)
        .collect::<AppResult<Vec<_>>>()?;
    let current = (season_number, episode_number);
    let episode_key = |source: &CardSource| {
        (
            source.season_number.unwrap_or(1),
            source.episode_number.unwrap_or(0),
        )
    };
    let prev_id = sources
        .iter()
        .rev()
        .find(|source| episode_key(source) < current)
        .map(|source| source.id);
    let mut batch: Vec<CardSource> = sources
        .into_iter()
        .filter(|source| Some(source.id) == prev_id || episode_key(source) > current)
        .collect();
    if batch.is_empty() {
        return Ok((None, None));
    }
    let cards = cards_for_sources(state, account_id, &batch).await?;
    batch.clear();
    let previous = prev_id.and_then(|id| cards.iter().find(|card| card.id == id).cloned());
    let after_cards: Vec<&WatchItemCard> = cards
        .iter()
        .filter(|card| Some(card.id) != prev_id)
        .collect();
    let next = after_cards
        .iter()
        .find(|card| !card.progress.as_ref().is_some_and(|p| p.watched))
        .copied()
        .or_else(|| after_cards.first().copied())
        .cloned();
    Ok((previous, next))
}

/// Load the item chars (genres/tags/studios/people) for one item.
#[derive(Debug, Clone, Default)]
pub struct ItemTaxonomy {
    pub genres: Vec<String>,
    pub tags: Vec<String>,
    pub studios: Vec<String>,
    pub people: Vec<PersonCredit>,
}

/// Batch-free single-item taxonomy loader (4 indexed lookups + one people query).
pub async fn load_item_taxonomy(state: &AppState, item_id: i64) -> AppResult<ItemTaxonomy> {
    let genres: Vec<String> = sqlx::query_scalar(
        "SELECT g.name FROM watch_genres g JOIN watch_item_genres ig ON ig.genre_id = g.id
         WHERE ig.item_id = ?1 ORDER BY g.name COLLATE NOCASE",
    )
    .bind(item_id)
    .fetch_all(state.db.library())
    .await?;
    let tags: Vec<String> = sqlx::query_scalar(
        "SELECT t.name FROM watch_tags t JOIN watch_item_tags it ON it.tag_id = t.id
         WHERE it.item_id = ?1 ORDER BY t.name COLLATE NOCASE",
    )
    .bind(item_id)
    .fetch_all(state.db.library())
    .await?;
    let studios: Vec<String> = sqlx::query_scalar(
        "SELECT st.name FROM watch_studios st JOIN watch_item_studios ist ON ist.studio_id = st.id
         WHERE ist.item_id = ?1 ORDER BY st.name COLLATE NOCASE",
    )
    .bind(item_id)
    .fetch_all(state.db.library())
    .await?;
    let rows = sqlx::query(
        "SELECT p.name, ip.role, ip.character, ip.ordering
         FROM watch_item_people ip JOIN watch_people p ON p.id = ip.person_id
         WHERE ip.item_id = ?1 ORDER BY ip.ordering, ip.id",
    )
    .bind(item_id)
    .fetch_all(state.db.library())
    .await?;
    let mut people = Vec::with_capacity(rows.len());
    for row in &rows {
        let character: String = row.try_get("character")?;
        people.push(PersonCredit {
            name: row.try_get("name")?,
            role: row.try_get("role")?,
            character: (!character.is_empty()).then_some(character),
            ordering: row.try_get("ordering")?,
        });
    }
    Ok(ItemTaxonomy {
        genres,
        tags,
        studios,
        people,
    })
}

/// Palette lookup for an item: item palette first, then its series palette.
pub async fn item_palette(
    state: &AppState,
    item_id: i64,
    series_id: Option<i64>,
) -> AppResult<Option<PaletteScheme>> {
    if let Some(found) =
        artwork_store::palette_for_entry(state, artwork_store::ITEM_KIND, item_id).await?
    {
        return Ok(Some(found.scheme));
    }
    if let Some(series_id) = series_id
        && let Some(found) = artwork_store::palette_for_entry(state, SERIES_KIND, series_id).await?
    {
        return Ok(Some(found.scheme));
    }
    Ok(None)
}

/// Series palette lookup.
pub async fn series_palette(state: &AppState, series_id: i64) -> AppResult<Option<PaletteScheme>> {
    Ok(
        artwork_store::palette_for_entry(state, SERIES_KIND, series_id)
            .await?
            .map(|found| found.scheme),
    )
}

/// Convenience: series title lookup (used when building a detail card source).
pub async fn series_title(db: &Db, series_id: i64) -> AppResult<Option<String>> {
    let title: Option<String> = sqlx::query_scalar("SELECT title FROM watch_series WHERE id = ?1")
        .bind(series_id)
        .fetch_optional(db.library())
        .await?;
    Ok(title)
}
