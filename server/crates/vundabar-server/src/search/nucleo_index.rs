//! In-memory `nucleo` fuzzy catalog index for both media spaces.
//!
//! The index is built lazily, per space, from batched SQLite queries (zero
//! N+1) and cached until the `search_rev` / `library_rev` meta counters
//! change. Before the searchable UTF-32 fields are materialised, a running
//! byte estimate of the entries is checked against
//! `Config::search_index_budget_mib`: when the estimate exceeds the budget the
//! build aborts early and the caller falls back to SQLite FTS5 (`fts.rs`).
//! No ungranted catalog data is ever returned: indexes cover the whole space
//! and ACL filtering happens per query against `accessible_library_ids`.
//!
//! Scoring model: free-text tokens become `nucleo` fuzzy atoms; each atom must
//! match at least one searchable field (title, subtitle/author/series, tags or
//! overview) and contributes the best weighted field score. Title matches
//! therefore outrank subtitle/tag matches, which outrank overview matches.
//! Tag-only queries (`@tag` without text) browse matching entries by title.

use std::collections::{HashMap, HashSet};

use futures_util::TryStreamExt;
use nucleo::pattern::{Atom, AtomKind, CaseMatching, Normalization, Pattern};
use nucleo::{Matcher, Utf32String};
use sqlx::Row;
use vundabar_types::{MediaSpace, ParsedQuery, SearchHit};

use crate::db::Db;
use crate::error::{AppError, AppResult};

use super::query::text_tokens;
use super::{AO3_LIBRARY_NAME, LibraryScope};

/// Rough per-entry struct/allocator overhead (in addition to stored strings).
const ENTRY_OVERHEAD_BYTES: usize = 192;
/// Relative field weights for fuzzy atom scoring.
const TITLE_WEIGHT: u32 = 8;
const SUBTITLE_WEIGHT: u32 = 4;
const TAGS_WEIGHT: u32 = 3;
const OVERVIEW_WEIGHT: u32 = 1;
/// Score used for tag-only browsing (no free-text relevance to rank by).
const TAG_ONLY_SCORE: f32 = 1.0;
const BYTES_PER_MIB: u64 = 1024 * 1024;

/// Revision tuple the index was built from (`meta` counters).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Revision {
    pub(crate) search_rev: i64,
    pub(crate) library_rev: i64,
}

/// Result of a (re)build attempt for one space.
pub(crate) enum IndexBuild {
    /// Fits within the configured budget and is ready for fuzzy queries.
    Ready(CatalogIndex),
    /// Estimated footprint exceeds the budget; caller must use FTS5.
    OverBudget {
        estimate_bytes: usize,
        budget_bytes: usize,
    },
}

/// One catalog entry before it is turned into a searchable index entry.
#[derive(Debug, Clone)]
pub(crate) struct CatalogEntry {
    space: MediaSpace,
    entry_id: i64,
    kind: String,
    title: String,
    /// Lowercased `sort_title`, used as the deterministic title tie-breaker.
    sort_key: String,
    subtitle: Option<String>,
    year: Option<i32>,
    overview: Option<String>,
    palette_seed: Option<u32>,
    /// `None` marks AO3-cached works (visible to any `read:read` caller).
    library_id: Option<i64>,
    library_name: String,
    route: String,
    poster_url: Option<String>,
    /// Lowercased tag names (deduplicated, sorted).
    tags: Vec<String>,
}

impl CatalogEntry {
    fn to_hit(&self, score: f32, matched_tags: &[String]) -> SearchHit {
        SearchHit {
            space: self.space,
            entry_id: self.entry_id,
            kind: self.kind.clone(),
            title: self.title.clone(),
            subtitle: self.subtitle.clone(),
            year: self.year,
            overview: self.overview.clone(),
            poster_url: self.poster_url.clone(),
            palette_seed: self.palette_seed,
            // AO3 works have no library row; the DTO uses `0` + "AO3".
            library_id: self.library_id.unwrap_or(0),
            library_name: self.library_name.clone(),
            route: self.route.clone(),
            score,
            matched_tags: matched_tags.to_vec(),
        }
    }
}

/// A catalog entry plus precomputed UTF-32 searchable fields.
struct IndexedEntry {
    entry: CatalogEntry,
    title: Utf32String,
    subtitle: Option<Utf32String>,
    tags: Option<Utf32String>,
    overview: Option<Utf32String>,
}

impl IndexedEntry {
    fn new(entry: CatalogEntry) -> Self {
        let title = Utf32String::from(entry.title.as_str());
        let subtitle = entry
            .subtitle
            .as_deref()
            .filter(|text| !text.trim().is_empty())
            .map(Utf32String::from);
        let tags = if entry.tags.is_empty() {
            None
        } else {
            Some(Utf32String::from(entry.tags.join(" ")))
        };
        let overview = entry
            .overview
            .as_deref()
            .filter(|text| !text.trim().is_empty())
            .map(Utf32String::from);
        Self {
            entry,
            title,
            subtitle,
            tags,
            overview,
        }
    }
}

/// Searchable in-memory catalog for one space.
pub(crate) struct CatalogIndex {
    entries: Vec<IndexedEntry>,
}

/// Poster/cover presence sets loaded from `media.db:artwork_cache` in one
/// batched query per space. `items` holds `watch_item` posters / `read_work`
/// covers; `series` holds `watch_series` posters / `read_series` covers.
pub(crate) struct ArtworkSets {
    items: HashSet<i64>,
    series: HashSet<i64>,
}

/// Convert a budget in MiB to bytes (saturating on 32-bit targets).
#[must_use]
pub(crate) fn budget_bytes(budget_mib: u64) -> usize {
    usize::try_from(budget_mib.saturating_mul(BYTES_PER_MIB)).unwrap_or(usize::MAX)
}

/// Whether an estimated index footprint must fall back to FTS5.
#[must_use]
pub(crate) fn should_fallback(estimate_bytes: usize, budget_mib: u64) -> bool {
    estimate_bytes > budget_bytes(budget_mib)
}

/// Bytes of the precomputed UTF-32 searchable copy of `text`: ASCII strings
/// stay byte-sized in `nucleo`; everything else is stored as 4-byte codepoints.
fn utf32_bytes(text: &str) -> usize {
    if text.is_ascii() {
        text.len()
    } else {
        text.chars().count().saturating_mul(4)
    }
}

/// Estimated bytes for one stored tag (lowercased name + UTF-32 copy + join
/// separator).
fn tag_bytes(tag: &str) -> usize {
    tag.len().saturating_add(utf32_bytes(tag)).saturating_add(1)
}

/// Estimate the in-memory footprint of one catalog entry, including both the
/// display strings kept for hits and the UTF-32 searchable copies.
#[must_use]
pub(crate) fn estimate_entry_bytes(entry: &CatalogEntry) -> usize {
    let mut bytes = ENTRY_OVERHEAD_BYTES;
    bytes = bytes
        .saturating_add(entry.route.len())
        .saturating_add(entry.library_name.len())
        .saturating_add(entry.sort_key.len())
        .saturating_add(entry.poster_url.as_deref().map_or(0, str::len));
    bytes = bytes
        .saturating_add(entry.title.len())
        .saturating_add(utf32_bytes(&entry.title));
    if let Some(subtitle) = &entry.subtitle {
        bytes = bytes
            .saturating_add(subtitle.len())
            .saturating_add(utf32_bytes(subtitle));
    }
    if let Some(overview) = &entry.overview {
        bytes = bytes
            .saturating_add(overview.len())
            .saturating_add(utf32_bytes(overview));
    }
    for tag in &entry.tags {
        bytes = bytes.saturating_add(tag_bytes(tag));
    }
    bytes
}

/// Load poster/cover presence sets from `media.db:artwork_cache` (one query).
pub(crate) async fn load_artwork_sets(db: &Db, space: MediaSpace) -> AppResult<ArtworkSets> {
    let (sql, item_kind, series_kind) = match space {
        MediaSpace::Watch => (
            "SELECT entry_kind, entry_id FROM artwork_cache WHERE space = 'watch' AND kind = 'poster'",
            "watch_item",
            "watch_series",
        ),
        MediaSpace::Read => (
            "SELECT entry_kind, entry_id FROM artwork_cache WHERE space = 'read' AND kind = 'cover'",
            "read_work",
            "read_series",
        ),
        MediaSpace::Listen => {
            return Ok(ArtworkSets {
                items: HashSet::new(),
                series: HashSet::new(),
            });
        }
    };
    let rows = sqlx::query(sql).fetch_all(db.media()).await?;
    let mut sets = ArtworkSets {
        items: HashSet::new(),
        series: HashSet::new(),
    };
    for row in rows {
        let kind: String = row.try_get("entry_kind")?;
        let id: i64 = row.try_get("entry_id")?;
        if kind == item_kind {
            sets.items.insert(id);
        } else if kind == series_kind {
            sets.series.insert(id);
        }
    }
    Ok(sets)
}

/// Load poster/cover presence sets from `media.db:artwork_cache` for specific
/// entry IDs only (indexed `IN (...)` lookups, zero full-table scan).
pub(crate) async fn load_artwork_sets_for(
    db: &Db,
    space: MediaSpace,
    item_ids: &[i64],
    series_ids: &[i64],
) -> AppResult<ArtworkSets> {
    let mut sets = ArtworkSets {
        items: HashSet::new(),
        series: HashSet::new(),
    };
    if item_ids.is_empty() && series_ids.is_empty() {
        return Ok(sets);
    }
    let (space_str, kind_str, item_kind, series_kind) = match space {
        MediaSpace::Watch => ("watch", "poster", "watch_item", "watch_series"),
        MediaSpace::Read => ("read", "cover", "read_work", "read_series"),
        MediaSpace::Listen => return Ok(sets),
    };
    const CHUNK: usize = 500;
    for (entry_kind, ids, target) in [
        (item_kind, item_ids, &mut sets.items),
        (series_kind, series_ids, &mut sets.series),
    ] {
        for chunk in ids.chunks(CHUNK) {
            let in_sql = crate::db::placeholders(4, chunk.len());
            let sql = format!(
                "SELECT entry_id FROM artwork_cache WHERE space = ?1 AND kind = ?2 AND entry_kind = ?3 AND entry_id IN ({in_sql})"
            );
            let mut query = sqlx::query(sqlx::AssertSqlSafe(sql))
                .bind(space_str)
                .bind(kind_str)
                .bind(entry_kind);
            for &id in chunk {
                query = query.bind(id);
            }
            for row in query.fetch_all(db.media()).await? {
                target.insert(row.try_get("entry_id")?);
            }
        }
    }
    Ok(sets)
}

/// Poster URL for a Watch hit.
///
/// URL shapes mirror the Watch catalog (`watch/cards.rs`) so search results
/// never 404 on the artwork endpoint:
/// * Series use the explicit `/watch/artwork/series/{id}/poster` route (series
///   ids collide with item ids, and the ambiguous route resolves items first).
/// * Films/episodes always use the item route `/watch/artwork/{item_id}/poster`.
///   For an episode without its own poster, that route resolves the episode
///   and falls back to its series poster; the URL is emitted only when either
///   the episode poster or the series poster exists.
#[must_use]
pub(crate) fn watch_poster_url(
    kind: &str,
    entry_id: i64,
    series_id: Option<i64>,
    sets: &ArtworkSets,
) -> Option<String> {
    if kind == "series" {
        return sets
            .series
            .contains(&entry_id)
            .then(|| format!("/api/v1/watch/artwork/series/{entry_id}/poster"));
    }
    let own = sets.items.contains(&entry_id);
    let series_fallback =
        kind == "episode" && series_id.is_some_and(|series_id| sets.series.contains(&series_id));
    (own || series_fallback).then(|| format!("/api/v1/watch/artwork/{entry_id}/poster"))
}

/// Cover URL for a Read hit, mirroring the Read catalog (`read/catalog_queries.rs`):
/// works use `/read/artwork/{work_id}/cover`, series use the explicit
/// `/read/artwork/series/{series_id}/cover` route (the ambiguous route resolves
/// works first and work/series ids collide).
#[must_use]
pub(crate) fn read_poster_url(kind: &str, entry_id: i64, sets: &ArtworkSets) -> Option<String> {
    if kind == "series" {
        return sets
            .series
            .contains(&entry_id)
            .then(|| format!("/api/v1/read/artwork/series/{entry_id}/cover"));
    }
    sets.items
        .contains(&entry_id)
        .then(|| format!("/api/v1/read/artwork/{entry_id}/cover"))
}

/// Tracks the running footprint estimate against the configured budget.
struct BudgetGuard {
    budget_mib: u64,
    estimate_bytes: usize,
}

impl BudgetGuard {
    fn new(budget_mib: u64) -> Self {
        Self {
            budget_mib,
            estimate_bytes: 0,
        }
    }

    fn add(&mut self, bytes: usize) {
        self.estimate_bytes = self.estimate_bytes.saturating_add(bytes);
    }

    fn exceeded(&self) -> bool {
        should_fallback(self.estimate_bytes, self.budget_mib)
    }

    fn over_budget(&self) -> IndexBuild {
        IndexBuild::OverBudget {
            estimate_bytes: self.estimate_bytes,
            budget_bytes: budget_bytes(self.budget_mib),
        }
    }
}

/// Build the fuzzy catalog for `space` within `budget_mib` (MiB).
pub(crate) async fn build_index(
    db: &Db,
    space: MediaSpace,
    budget_mib: u64,
) -> AppResult<IndexBuild> {
    match space {
        MediaSpace::Watch => build_watch(db, budget_mib).await,
        MediaSpace::Read => build_read(db, budget_mib).await,
        MediaSpace::Listen => Ok(IndexBuild::Ready(CatalogIndex {
            entries: Vec::new(),
        })),
    }
}

async fn build_watch(db: &Db, budget_mib: u64) -> AppResult<IndexBuild> {
    let artwork = load_artwork_sets(db, MediaSpace::Watch).await?;
    let mut guard = BudgetGuard::new(budget_mib);
    let mut entries: Vec<CatalogEntry> = Vec::new();

    // Films + episodes (series title as the episode subtitle).
    let item_sql = "SELECT i.id, i.library_id, i.kind, i.title, i.sort_title, i.year, i.overview,
                           i.palette_seed, i.series_id, s.title AS series_title, l.name AS library_name
                    FROM watch_items i
                    JOIN libraries l ON l.id = i.library_id AND l.space = 'watch'
                    LEFT JOIN watch_series s ON s.id = i.series_id AND s.library_id = i.library_id
                    WHERE i.kind IN ('film', 'episode')";
    let mut rows = sqlx::query(item_sql).fetch(db.library());
    while let Some(row) = rows.try_next().await? {
        let id: i64 = row.try_get("id")?;
        let kind: String = row.try_get("kind")?;
        let series_id: Option<i64> = row.try_get("series_id")?;
        let series_title: Option<String> = row.try_get("series_title")?;
        let poster_url = watch_poster_url(&kind, id, series_id, &artwork);
        let entry = CatalogEntry {
            space: MediaSpace::Watch,
            entry_id: id,
            title: row.try_get("title")?,
            sort_key: row.try_get::<String, _>("sort_title")?.to_lowercase(),
            subtitle: if kind == "episode" {
                series_title
            } else {
                None
            },
            year: row.try_get("year")?,
            overview: row.try_get("overview")?,
            palette_seed: row
                .try_get::<Option<i64>, _>("palette_seed")?
                .map(|seed| seed as u32),
            library_id: Some(row.try_get("library_id")?),
            library_name: row.try_get("library_name")?,
            route: format!("/watch/item/{id}"),
            poster_url,
            tags: Vec::new(),
            kind,
        };
        guard.add(estimate_entry_bytes(&entry));
        if guard.exceeded() {
            return Ok(guard.over_budget());
        }
        entries.push(entry);
    }

    // Item tags in one batched JOIN (never per item).
    let tag_sql = "SELECT it.item_id AS entry_id, t.name AS name
                   FROM watch_item_tags it
                   JOIN watch_tags t ON t.id = it.tag_id";
    let tag_rows = sqlx::query(tag_sql).fetch_all(db.library()).await?;
    let mut tag_map: HashMap<i64, Vec<String>> = HashMap::new();
    for row in tag_rows {
        tag_map
            .entry(row.try_get("entry_id")?)
            .or_default()
            .push(row.try_get("name")?);
    }
    if let Some(over) = apply_tags(&mut entries, tag_map, &mut guard) {
        return Ok(over);
    }

    // Series entries (searched alongside episodes; no tag rows exist for series).
    let series_sql = "SELECT s.id, s.library_id, s.title, s.sort_title, s.year, s.overview,
                             s.palette_seed, l.name AS library_name
                      FROM watch_series s
                      JOIN libraries l ON l.id = s.library_id AND l.space = 'watch'";
    let mut rows = sqlx::query(series_sql).fetch(db.library());
    while let Some(row) = rows.try_next().await? {
        let id: i64 = row.try_get("id")?;
        let entry = CatalogEntry {
            space: MediaSpace::Watch,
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
            library_id: Some(row.try_get("library_id")?),
            library_name: row.try_get("library_name")?,
            route: format!("/watch/series/{id}"),
            poster_url: watch_poster_url("series", id, None, &artwork),
            tags: Vec::new(),
        };
        guard.add(estimate_entry_bytes(&entry));
        if guard.exceeded() {
            return Ok(guard.over_budget());
        }
        entries.push(entry);
    }

    drop(artwork);
    finish_entries(entries).await
}

async fn build_read(db: &Db, budget_mib: u64) -> AppResult<IndexBuild> {
    let artwork = load_artwork_sets(db, MediaSpace::Read).await?;
    let mut guard = BudgetGuard::new(budget_mib);
    let mut entries: Vec<CatalogEntry> = Vec::new();

    // Works in accessible read libraries plus AO3-cached works (`library_id
    // IS NULL`, visible to any `read:read` caller).
    let work_sql = "SELECT w.id, w.library_id, w.kind, w.title, w.sort_title, w.author, w.year,
                           w.overview, w.palette_seed, l.name AS library_name
                    FROM read_works w
                    LEFT JOIN libraries l ON l.id = w.library_id AND l.space = 'read'
                    WHERE w.library_id IS NULL OR l.id IS NOT NULL";
    let mut rows = sqlx::query(work_sql).fetch(db.library());
    while let Some(row) = rows.try_next().await? {
        let id: i64 = row.try_get("id")?;
        let kind: String = row.try_get("kind")?;
        let library_id: Option<i64> = row.try_get("library_id")?;
        let library_name: Option<String> = row.try_get("library_name")?;
        let poster_url = read_poster_url(&kind, id, &artwork);
        let entry = CatalogEntry {
            space: MediaSpace::Read,
            entry_id: id,
            title: row.try_get("title")?,
            sort_key: row.try_get::<String, _>("sort_title")?.to_lowercase(),
            subtitle: row.try_get("author")?,
            year: row.try_get("year")?,
            overview: row.try_get("overview")?,
            palette_seed: row
                .try_get::<Option<i64>, _>("palette_seed")?
                .map(|seed| seed as u32),
            library_id,
            library_name: library_name.unwrap_or_else(|| AO3_LIBRARY_NAME.to_owned()),
            route: format!("/read/work/{id}"),
            poster_url,
            tags: Vec::new(),
            kind,
        };
        guard.add(estimate_entry_bytes(&entry));
        if guard.exceeded() {
            return Ok(guard.over_budget());
        }
        entries.push(entry);
    }

    // Work tags in one batched JOIN.
    let tag_sql = "SELECT wt.work_id AS entry_id, t.name AS name
                   FROM read_work_tags wt
                   JOIN read_tags t ON t.id = wt.tag_id";
    let tag_rows = sqlx::query(tag_sql).fetch_all(db.library()).await?;
    let mut tag_map: HashMap<i64, Vec<String>> = HashMap::new();
    for row in tag_rows {
        tag_map
            .entry(row.try_get("entry_id")?)
            .or_default()
            .push(row.try_get("name")?);
    }
    if let Some(over) = apply_tags(&mut entries, tag_map, &mut guard) {
        return Ok(over);
    }

    // Read series entries.
    let series_sql = "SELECT s.id, s.library_id, s.title, s.sort_title, s.year, s.overview,
                             s.palette_seed, l.name AS library_name
                      FROM read_series s
                      JOIN libraries l ON l.id = s.library_id AND l.space = 'read'";
    let mut rows = sqlx::query(series_sql).fetch(db.library());
    while let Some(row) = rows.try_next().await? {
        let id: i64 = row.try_get("id")?;
        let entry = CatalogEntry {
            space: MediaSpace::Read,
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
            library_id: Some(row.try_get("library_id")?),
            library_name: row.try_get("library_name")?,
            route: format!("/read/series/{id}"),
            poster_url: read_poster_url("series", id, &artwork),
            tags: Vec::new(),
        };
        guard.add(estimate_entry_bytes(&entry));
        if guard.exceeded() {
            return Ok(guard.over_budget());
        }
        entries.push(entry);
    }

    drop(artwork);
    finish_entries(entries).await
}

/// Lowercase, deduplicate and attach tag names to entries (item/work entries
/// only; they are the only entries present when this runs), updating the
/// budget estimate as tags are added.
fn apply_tags(
    entries: &mut [CatalogEntry],
    mut tags: HashMap<i64, Vec<String>>,
    guard: &mut BudgetGuard,
) -> Option<IndexBuild> {
    for entry in entries {
        let Some(names) = tags.remove(&entry.entry_id) else {
            continue;
        };
        let mut lowered: Vec<String> = names
            .into_iter()
            .map(|name| name.trim().to_lowercase())
            .filter(|name| !name.is_empty())
            .collect();
        lowered.sort();
        lowered.dedup();
        for tag in &lowered {
            guard.add(tag_bytes(tag));
        }
        if guard.exceeded() {
            return Some(guard.over_budget());
        }
        entry.tags = lowered;
    }
    None
}

/// Materialise UTF-32 searchable fields on the blocking pool so large catalogs
/// never stall the Tokio runtime.
async fn finish_entries(entries: Vec<CatalogEntry>) -> AppResult<IndexBuild> {
    let indexed = tokio::task::spawn_blocking(move || {
        entries
            .into_iter()
            .map(IndexedEntry::new)
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|err| AppError::internal(format!("search index build worker failed: {err}")))?;
    Ok(IndexBuild::Ready(CatalogIndex { entries: indexed }))
}

/// Run a fuzzy search over the in-memory catalog.
///
/// `scope` combines ACL `accessible_library_ids` with any `@<LibraryName>` /
/// `!@<LibraryName>` directives resolved by `SearchService`. `limit` is
/// clamped to `1..=50`.
#[must_use]
pub(crate) fn search(
    index: &CatalogIndex,
    parsed: &ParsedQuery,
    scope: &LibraryScope,
    limit: usize,
) -> Vec<SearchHit> {
    let limit = limit.clamp(1, 50);
    let tokens = text_tokens(&parsed.text);
    let has_text = !tokens.is_empty();
    let has_include = !parsed.include_tags.is_empty() || scope.filtered;
    if !has_text && !has_include {
        // Empty query (or exclude-only / `!@<Library>` alone) returns nothing.
        return Vec::new();
    }
    let pattern = has_text.then(|| {
        Pattern::new(
            &tokens.join(" "),
            CaseMatching::Ignore,
            Normalization::Smart,
            AtomKind::Fuzzy,
        )
    });
    if let Some(pattern) = &pattern
        && pattern.atoms.is_empty()
    {
        return Vec::new();
    }

    let mut matcher = Matcher::default();
    let mut scored: Vec<(f32, &CatalogEntry)> = Vec::new();
    for indexed in &index.entries {
        let entry = &indexed.entry;
        if !entry_allowed(entry, scope) || !tags_match(&entry.tags, parsed) {
            continue;
        }
        let score = match &pattern {
            Some(pattern) => match score_entry(indexed, pattern, &mut matcher) {
                Some(score) => score as f32,
                None => continue,
            },
            None => TAG_ONLY_SCORE,
        };
        scored.push((score, entry));
    }

    scored.sort_by(|(score_a, entry_a), (score_b, entry_b)| {
        score_b
            .total_cmp(score_a)
            .then_with(|| entry_a.sort_key.cmp(&entry_b.sort_key))
            .then_with(|| entry_a.entry_id.cmp(&entry_b.entry_id))
    });
    scored.truncate(limit);
    let matched_tags = parsed.include_tags.as_slice();
    scored
        .into_iter()
        .map(|(score, entry)| entry.to_hit(score, matched_tags))
        .collect()
}

/// ACL + space + `@<Library>` scope isolation: entries in allowed libraries,
/// plus AO3-cached works (no library row) when `scope.allow_ao3` is true.
fn entry_allowed(entry: &CatalogEntry, scope: &LibraryScope) -> bool {
    match entry.library_id {
        Some(library_id) => scope.ids.contains(&library_id),
        None => entry.space == MediaSpace::Read && scope.allow_ao3,
    }
}

/// `@tag` includes are ANDed; `!@tag` excludes anything carrying the tag.
/// Series entries carry no tags, so an include filter excludes them while an
/// exclude-only filter leaves them untouched.
fn tags_match(tags: &[String], parsed: &ParsedQuery) -> bool {
    parsed
        .include_tags
        .iter()
        .all(|wanted| tags.contains(wanted))
        && parsed
            .exclude_tags
            .iter()
            .all(|banned| !tags.contains(banned))
}

/// Score one atom against one searchable field (weighted).
fn atom_field_score(
    atom: &Atom,
    field: Option<&Utf32String>,
    weight: u32,
    matcher: &mut Matcher,
) -> Option<u32> {
    let field = field?;
    atom.score(field.slice(..), matcher)
        .map(|score| u32::from(score).saturating_mul(weight))
}

/// Require every atom to match at least one field; sum each atom's best
/// weighted field score.
fn score_entry(entry: &IndexedEntry, pattern: &Pattern, matcher: &mut Matcher) -> Option<u32> {
    let mut total = 0u32;
    for atom in &pattern.atoms {
        let best = [
            atom_field_score(atom, Some(&entry.title), TITLE_WEIGHT, matcher),
            atom_field_score(atom, entry.subtitle.as_ref(), SUBTITLE_WEIGHT, matcher),
            atom_field_score(atom, entry.tags.as_ref(), TAGS_WEIGHT, matcher),
            atom_field_score(atom, entry.overview.as_ref(), OVERVIEW_WEIGHT, matcher),
        ]
        .into_iter()
        .flatten()
        .max()?;
        total = total.saturating_add(best);
    }
    Some(total)
}

#[cfg(test)]
#[path = "nucleo_index_tests.rs"]
mod tests;
