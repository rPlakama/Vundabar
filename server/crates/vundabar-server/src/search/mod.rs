//! Space-scoped hybrid search: an in-memory `nucleo` fuzzy catalog within the
//! configured memory budget, with a SQLite FTS5 fallback, `@tag` / `!@tag`
//! filtering, `@<LibraryName>` / `!@<LibraryName>` library scoping (plus
//! `@AO3` in the Read space) and strict ACL/space isolation.
//!
//! * [`query`] parses `@tag`, `!@tag`, `@<LibraryName>`, `!@<LibraryName>`,
//!   Read-space `@AO3`, quoted multi-word names and free text out of the query
//!   string and tokenises the free-text remainder.
//! * [`nucleo_index`] lazily builds one in-memory index per space from batched
//!   SQLite queries (zero N+1) and caches it until the `search_rev` or
//!   `library_rev` `meta` counters change. When the estimated footprint
//!   exceeds `Config::search_index_budget_mib` the build aborts early and the
//!   service serves the request through [`fts`] with `mode: "fts"`,
//!   `fallback: true` and the over-budget warning.
//! * [`fts`] queries `watch_items_fts` / `read_works_fts` (sanitized `MATCH`,
//!   LIKE retry on FTS errors) and combines them with tag `EXISTS` filters and
//!   the caller's ACL library filter.
//!
//! Both engines index the whole space and apply ACL filtering per request via
//! `accessible_library_ids`; AO3-cached works (`read_works.library_id IS NULL`)
//! are visible to any caller holding `read:read` (their `SearchHit` uses the
//! sentinel `library_id: 0` and `library_name: "AO3"` because the DTO field is
//! non-optional). Poster/cover URLs are only emitted when a matching
//! `media.db:artwork_cache` row exists, checked in one batched query per space.
//!
//! `@<LibraryName>` / `!@<LibraryName>` directives are resolved per request
//! against the caller's accessible libraries (exact name match after trim +
//! lowercase). An accessible library whose name equals a content tag wins:
//! the directive filters libraries and is not also used as a tag. An
//! inaccessible library name stays in the tag list, so ACL boundaries are
//! never disclosed. In Read space `@AO3` targets AO3-cached works and, when
//! one exists, an accessible Read library literally named `AO3`; `!@AO3`
//! excludes both. `@AO3` has no special meaning in Watch space: it resolves
//! like any other library/tag directive (a Watch library named `AO3` first).
//! Exclude-only queries (no text and no include/library filter) return no
//! results, mirroring `!@tag` alone.
//!
//! Budget source: `Config::search_index_budget_mib` (YAML
//! `search_index_budget_mib` / `VUNDABAR_SEARCH_BUDGET_MIB`; default 64 MiB).
//! The admin-editable `server_settings` mirror is intentionally not consulted
//! for live index sizing — the configured budget is fixed for the process.
//!
//! `GET /api/v1/search?space=watch|read&q=...&limit=...` (default limit 24,
//! clamped to `1..=50`; default space `watch`).

pub mod fts;
mod listen_fts;
pub mod nucleo_index;
pub mod query;
mod sql;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use parking_lot::Mutex as SyncMutex;
use serde::Deserialize;
use sqlx::Row;
use tokio::sync::Mutex as AsyncMutex;
use vundabar_types::{
    ApiKeyScope, MAX_SEARCH_LIMIT, MediaSpace, ParsedQuery, SearchMode, SearchResponse,
};

use crate::auth::acl::{AuthContext, accessible_library_ids};
use crate::auth::extractors::AuthUser;
use crate::config::Config;
use crate::db::Db;
use crate::error::{AppError, AppResult};
use crate::events::EventBus;
use crate::state::AppState;

use nucleo_index::{CatalogIndex, IndexBuild, Revision};

pub use query::parse_query;

/// Library name reported for AO3-cached works that have no `libraries` row.
pub(crate) const AO3_LIBRARY_NAME: &str = "AO3";
/// Non-fatal warning returned when the fuzzy index is over its memory budget.
pub(crate) const OVER_BUDGET_WARNING: &str = "search index over memory budget; using FTS5";
/// Default page size for `GET /api/v1/search`.
const DEFAULT_SEARCH_LIMIT: u32 = 24;

/// Query string parameters for `GET /api/v1/search`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SearchQuery {
    /// `watch` (default) or `read`.
    #[serde(default)]
    pub space: Option<String>,
    /// Raw query supporting `@tag`, `!@tag`, `@<LibraryName>`,
    /// `!@<LibraryName>`, Read-space `@AO3`, quoted multi-word names and free
    /// text.
    #[serde(default)]
    pub q: Option<String>,
    /// Page size, clamped to `1..=50` (default 24).
    #[serde(default)]
    pub limit: Option<u32>,
}

/// Effective library scope after applying ACLs and any `@<LibraryName>` /
/// `!@<LibraryName>` (or Read-space `@AO3`) directives parsed out of the
/// search query.
#[derive(Debug, Clone)]
pub(crate) struct LibraryScope {
    /// Library ids the query may return entries from (`ACL ∩ include − exclude`).
    pub(crate) ids: Vec<i64>,
    /// Whether AO3-cached works (`library_id IS NULL`, Read space only) are in scope.
    pub(crate) allow_ao3: bool,
    /// True when at least one library was explicitly included (`@<Library>` or
    /// Read `@AO3`). Enables library-only browsing; an exclude-only
    /// `!@<Library>` leaves this `false` so it returns nothing like `!@tag`.
    pub(crate) filtered: bool,
}

impl LibraryScope {
    /// Default unfiltered scope for unit tests and queries without `@<Library>`.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn unfiltered(space: MediaSpace, ids: &[i64]) -> Self {
        Self {
            ids: ids.to_vec(),
            allow_ao3: space == MediaSpace::Read,
            filtered: false,
        }
    }
}

/// Partition `@token` / `!@token` directives into library filters (matching an
/// accessible library's exact name, or `@ao3` in Read space) versus regular
/// content tags. Inaccessible library names stay in the tag list so ACL
/// boundaries are never leaked, and a matching accessible library takes
/// priority over a content tag with the same name. Runs at most one
/// `libraries` query per search (none when the caller can access no library).
async fn resolve_library_scope(
    db: &Db,
    space: MediaSpace,
    parsed: &ParsedQuery,
    accessible_ids: &[i64],
) -> AppResult<(LibraryScope, ParsedQuery)> {
    let default_scope = LibraryScope {
        ids: accessible_ids.to_vec(),
        allow_ao3: space == MediaSpace::Read,
        filtered: false,
    };
    if parsed.include_tags.is_empty() && parsed.exclude_tags.is_empty() {
        return Ok((default_scope, parsed.clone()));
    }

    let mut by_name: HashMap<String, Vec<i64>> = HashMap::new();
    if !accessible_ids.is_empty() {
        let accessible_set: HashSet<i64> = accessible_ids.iter().copied().collect();
        let rows = sqlx::query("SELECT id, name FROM libraries WHERE space = ?1")
            .bind(space.as_str())
            .fetch_all(db.library())
            .await?;
        for row in rows {
            let id: i64 = row.try_get("id")?;
            if !accessible_set.contains(&id) {
                continue;
            }
            let name: String = row.try_get("name")?;
            let key = name.trim().to_lowercase();
            if !key.is_empty() {
                by_name.entry(key).or_default().push(id);
            }
        }
    }

    let ao3_key = AO3_LIBRARY_NAME.to_lowercase();
    let is_ao3 = |token: &str| space == MediaSpace::Read && token == ao3_key;
    let mut included_libs: Vec<i64> = Vec::new();
    let mut included_ao3 = false;
    let mut filtered = false;
    let mut effective_include_tags: Vec<String> = Vec::new();

    for token in &parsed.include_tags {
        let library_ids = by_name.get(token);
        if let Some(ids) = library_ids {
            filtered = true;
            for &id in ids {
                if !included_libs.contains(&id) {
                    included_libs.push(id);
                }
            }
        }
        if is_ao3(token) {
            filtered = true;
            included_ao3 = true;
        } else if library_ids.is_none() {
            effective_include_tags.push(token.clone());
        }
    }

    let mut excluded_libs: HashSet<i64> = HashSet::new();
    let mut excluded_ao3 = false;
    let mut effective_exclude_tags: Vec<String> = Vec::new();

    for token in &parsed.exclude_tags {
        let library_ids = by_name.get(token);
        if let Some(ids) = library_ids {
            excluded_libs.extend(ids.iter().copied());
        }
        if is_ao3(token) {
            excluded_ao3 = true;
        } else if library_ids.is_none() {
            effective_exclude_tags.push(token.clone());
        }
    }

    let mut final_ids = if filtered {
        included_libs
    } else {
        accessible_ids.to_vec()
    };
    if !excluded_libs.is_empty() {
        final_ids.retain(|id| !excluded_libs.contains(id));
    }
    let allow_ao3 = if excluded_ao3 {
        false
    } else if filtered {
        included_ao3
    } else {
        space == MediaSpace::Read
    };

    let effective_parsed = ParsedQuery {
        text: parsed.text.clone(),
        include_tags: effective_include_tags,
        exclude_tags: effective_exclude_tags,
    };
    Ok((
        LibraryScope {
            ids: final_ids,
            allow_ao3,
            filtered,
        },
        effective_parsed,
    ))
}

/// Cached index decision for one space at a given revision.
#[derive(Clone)]
struct CachedIndex {
    revision: Revision,
    state: IndexState,
}

/// Effective engine for a space: fuzzy index ready, or over budget (FTS5).
#[derive(Clone)]
enum IndexState {
    Ready(Arc<CatalogIndex>),
    OverBudget,
}

/// Search service shared through `AppState`.
pub struct SearchService {
    config: Arc<Config>,
    db: Arc<Db>,
    _events: Arc<EventBus>,
    watch_slot: SyncMutex<Option<CachedIndex>>,
    read_slot: SyncMutex<Option<CachedIndex>>,
    listen_slot: SyncMutex<Option<CachedIndex>>,
    /// Serialises lazy (re)builds so concurrent searches do not each build.
    build_lock: AsyncMutex<()>,
}

impl SearchService {
    /// Construct the service sharing an existing `Arc<Config>`.
    #[must_use]
    pub fn with_shared_config(config: Arc<Config>, db: Arc<Db>, events: Arc<EventBus>) -> Self {
        Self {
            config,
            db,
            _events: events,
            watch_slot: SyncMutex::new(None),
            read_slot: SyncMutex::new(None),
            listen_slot: SyncMutex::new(None),
            build_lock: AsyncMutex::new(()),
        }
    }

    /// Construct the service (indexes build lazily on first search).
    #[must_use]
    pub fn new(config: &Config, db: Arc<Db>, events: Arc<EventBus>) -> Self {
        Self::with_shared_config(Arc::new(config.clone()), db, events)
    }

    /// Run a space-scoped, ACL-filtered search.
    ///
    /// Enforces the space's read scope (`read:watch` / `read:read`) in
    /// addition to the handler check, clamps `limit` to `1..=50`, and returns
    /// `mode: nucleo` when the fuzzy index fits the memory budget or
    /// `mode: fts` + `fallback: true` otherwise.
    pub async fn search(
        &self,
        auth: &AuthContext,
        space: MediaSpace,
        raw_query: &str,
        limit: usize,
    ) -> AppResult<SearchResponse> {
        auth.require_scope(match space {
            MediaSpace::Watch => ApiKeyScope::ReadWatch,
            MediaSpace::Read => ApiKeyScope::ReadRead,
            MediaSpace::Listen => ApiKeyScope::ReadListen,
        })?;
        let limit = limit.clamp(1, MAX_SEARCH_LIMIT as usize);
        let parsed = parse_query(raw_query);
        let library_ids = accessible_library_ids(&self.db, auth, space).await?;
        let (scope, effective_parsed) =
            resolve_library_scope(&self.db, space, &parsed, &library_ids).await?;
        let (results, mode, fallback, warning) = self
            .run_space_search(space, &effective_parsed, &scope, limit)
            .await?;
        let total = results.len();
        Ok(SearchResponse {
            space,
            query: raw_query.to_owned(),
            mode,
            include_tags: parsed.include_tags,
            exclude_tags: parsed.exclude_tags,
            results,
            total,
            fallback,
            warning,
        })
    }

    /// Execute a universal hybrid search across every space the caller's scopes
    /// allow (`Watch` and/or `Read`). `@<Library>` and `@AO3` directives narrow
    /// to matching libraries across spaces without leaking library names into
    /// content-tag matching for the other space.
    pub async fn search_all(
        &self,
        auth: &AuthContext,
        raw_query: &str,
        limit: usize,
    ) -> AppResult<SearchResponse> {
        let can_watch = auth.require_scope(ApiKeyScope::ReadWatch).is_ok();
        let can_read = auth.require_scope(ApiKeyScope::ReadRead).is_ok();
        let can_listen = auth.require_scope(ApiKeyScope::ReadListen).is_ok();
        if !can_watch && !can_read && !can_listen {
            return Err(AppError::forbidden(
                "API key lacks required search scope (read:watch, read:read, or read:listen)",
            ));
        }
        let limit = limit.clamp(1, MAX_SEARCH_LIMIT as usize);
        let parsed = parse_query(raw_query);

        let watch_ids = if can_watch {
            accessible_library_ids(&self.db, auth, MediaSpace::Watch).await?
        } else {
            Vec::new()
        };
        let read_ids = if can_read {
            accessible_library_ids(&self.db, auth, MediaSpace::Read).await?
        } else {
            Vec::new()
        };
        let listen_ids = if can_listen {
            accessible_library_ids(&self.db, auth, MediaSpace::Listen).await?
        } else {
            Vec::new()
        };

        let (watch_scope, watch_parsed) = if can_watch {
            resolve_library_scope(&self.db, MediaSpace::Watch, &parsed, &watch_ids).await?
        } else {
            (
                LibraryScope {
                    ids: Vec::new(),
                    allow_ao3: false,
                    filtered: false,
                },
                parsed.clone(),
            )
        };
        let (read_scope, read_parsed) = if can_read {
            resolve_library_scope(&self.db, MediaSpace::Read, &parsed, &read_ids).await?
        } else {
            (
                LibraryScope {
                    ids: Vec::new(),
                    allow_ao3: false,
                    filtered: false,
                },
                parsed.clone(),
            )
        };
        let listen_scope = LibraryScope {
            ids: listen_ids,
            allow_ao3: false,
            filtered: false,
        };

        // Any directive that resolved to a library (or @AO3) in either space
        // is a library directive globally, not a content tag in the other space.
        let any_library_filter = watch_scope.filtered || read_scope.filtered;
        let watch_include_set: HashSet<&str> = watch_parsed
            .include_tags
            .iter()
            .map(String::as_str)
            .collect();
        let read_include_set: HashSet<&str> = read_parsed
            .include_tags
            .iter()
            .map(String::as_str)
            .collect();
        let watch_exclude_set: HashSet<&str> = watch_parsed
            .exclude_tags
            .iter()
            .map(String::as_str)
            .collect();
        let read_exclude_set: HashSet<&str> = read_parsed
            .exclude_tags
            .iter()
            .map(String::as_str)
            .collect();

        let shared_parsed = ParsedQuery {
            text: parsed.text.clone(),
            include_tags: parsed
                .include_tags
                .iter()
                .filter(|t| {
                    (!can_watch || watch_include_set.contains(t.as_str()))
                        && (!can_read || read_include_set.contains(t.as_str()))
                })
                .cloned()
                .collect(),
            exclude_tags: parsed
                .exclude_tags
                .iter()
                .filter(|t| {
                    (!can_watch || watch_exclude_set.contains(t.as_str()))
                        && (!can_read || read_exclude_set.contains(t.as_str()))
                })
                .cloned()
                .collect(),
        };

        let run_watch = can_watch && (!any_library_filter || watch_scope.filtered);
        let run_read = can_read && (!any_library_filter || read_scope.filtered);
        let run_listen = can_listen && !any_library_filter && !listen_scope.ids.is_empty();

        let mut combined = Vec::new();
        let mut any_fallback = false;
        let mut warning: Option<String> = None;

        if run_watch {
            let (hits, _, fb, warn) = self
                .run_space_search(MediaSpace::Watch, &shared_parsed, &watch_scope, limit)
                .await?;
            combined.extend(hits);
            any_fallback |= fb;
            if warning.is_none() {
                warning = warn;
            }
        }
        if run_read {
            let (hits, _, fb, warn) = self
                .run_space_search(MediaSpace::Read, &shared_parsed, &read_scope, limit)
                .await?;
            combined.extend(hits);
            any_fallback |= fb;
            if warning.is_none() {
                warning = warn;
            }
        }
        if run_listen {
            let (hits, _, fb, warn) = self
                .run_space_search(MediaSpace::Listen, &shared_parsed, &listen_scope, limit)
                .await?;
            combined.extend(hits);
            any_fallback |= fb;
            if warning.is_none() {
                warning = warn;
            }
        }

        combined.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
                .then_with(|| a.entry_id.cmp(&b.entry_id))
        });
        combined.truncate(limit);

        let total = combined.len();
        let mode = if any_fallback {
            SearchMode::Fts
        } else {
            SearchMode::Nucleo
        };
        Ok(SearchResponse {
            space: if !can_watch && can_read {
                MediaSpace::Read
            } else {
                MediaSpace::Watch
            },
            query: raw_query.to_owned(),
            mode,
            include_tags: parsed.include_tags,
            exclude_tags: parsed.exclude_tags,
            results: combined,
            total,
            fallback: any_fallback,
            warning,
        })
    }

    async fn run_space_search(
        &self,
        space: MediaSpace,
        effective_parsed: &ParsedQuery,
        scope: &LibraryScope,
        limit: usize,
    ) -> AppResult<(
        Vec<vundabar_types::SearchHit>,
        SearchMode,
        bool,
        Option<String>,
    )> {
        // Listen tracks are searched through `listen_tracks_fts` directly
        // (`search::listen_fts`): FTS is the primary Listen engine, so the
        // response carries `mode: "fts"` with `fallback: false` and cover URLs
        // are resolved inside the Listen query.
        if space == MediaSpace::Listen {
            let results = fts::search_fts(&self.db, space, effective_parsed, scope, limit).await?;
            return Ok((results, SearchMode::Fts, false, None));
        }
        let state = self.resolve_index(space).await?;
        let mut results = match &state {
            IndexState::Ready(index) => {
                let index = Arc::clone(index);
                let parsed_for_worker = effective_parsed.clone();
                let scope_for_worker = scope.clone();
                tokio::task::spawn_blocking(move || {
                    nucleo_index::search(
                        index.as_ref(),
                        &parsed_for_worker,
                        &scope_for_worker,
                        limit,
                    )
                })
                .await
                .map_err(|err| AppError::internal(format!("search worker failed: {err}")))?
            }
            IndexState::OverBudget => {
                fts::search_fts(&self.db, space, effective_parsed, scope, limit).await?
            }
        };
        self.hydrate_posters(space, &mut results).await?;
        let (mode, fallback, warning) = match state {
            IndexState::Ready(_) => (SearchMode::Nucleo, false, None),
            IndexState::OverBudget => (SearchMode::Fts, true, Some(OVER_BUDGET_WARNING.to_owned())),
        };
        Ok((results, mode, fallback, warning))
    }

    /// Refresh `poster_url` on returned hits from live `media.db:artwork_cache`
    /// so posters added/extracted after the Nucleo index was built appear
    /// immediately without waiting for `search_rev` to bump.
    async fn hydrate_posters(
        &self,
        space: MediaSpace,
        hits: &mut [vundabar_types::SearchHit],
    ) -> AppResult<()> {
        if hits.is_empty() {
            return Ok(());
        }
        let mut episode_series: HashMap<i64, i64> = HashMap::new();
        if space == MediaSpace::Watch {
            let episode_ids: Vec<i64> = hits
                .iter()
                .filter(|h| h.kind == "episode")
                .map(|h| h.entry_id)
                .collect();
            if !episode_ids.is_empty() {
                let placeholders = crate::db::qmarks(episode_ids.len());
                let sql = format!(
                    "SELECT id, series_id FROM watch_items WHERE series_id IS NOT NULL AND id IN ({placeholders})"
                );
                let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
                for id in episode_ids {
                    query = query.bind(id);
                }
                for row in query.fetch_all(self.db.library()).await? {
                    let id: i64 = row.try_get("id")?;
                    let series_id: i64 = row.try_get("series_id")?;
                    episode_series.insert(id, series_id);
                }
            }
        }
        let mut item_ids: Vec<i64> = hits
            .iter()
            .filter(|h| h.kind != "series")
            .map(|h| h.entry_id)
            .collect();
        item_ids.sort_unstable();
        item_ids.dedup();
        let mut series_ids: Vec<i64> = hits
            .iter()
            .filter(|h| h.kind == "series")
            .map(|h| h.entry_id)
            .chain(episode_series.values().copied())
            .collect();
        series_ids.sort_unstable();
        series_ids.dedup();
        let artwork =
            nucleo_index::load_artwork_sets_for(&self.db, space, &item_ids, &series_ids).await?;
        for hit in hits.iter_mut() {
            hit.poster_url = match space {
                MediaSpace::Watch => nucleo_index::watch_poster_url(
                    &hit.kind,
                    hit.entry_id,
                    episode_series.get(&hit.entry_id).copied(),
                    &artwork,
                ),
                MediaSpace::Read => {
                    nucleo_index::read_poster_url(&hit.kind, hit.entry_id, &artwork)
                }
                MediaSpace::Listen => None,
            };
        }
        Ok(())
    }

    fn slot(&self, space: MediaSpace) -> &SyncMutex<Option<CachedIndex>> {
        match space {
            MediaSpace::Watch => &self.watch_slot,
            MediaSpace::Read => &self.read_slot,
            MediaSpace::Listen => &self.listen_slot,
        }
    }

    async fn current_revision(&self) -> AppResult<Revision> {
        let search_rev = self.db.meta_counter("search_rev").await?;
        let library_rev = self.db.meta_counter("library_rev").await?;
        Ok(Revision {
            search_rev,
            library_rev,
        })
    }

    fn cached(&self, space: MediaSpace, revision: Revision) -> Option<IndexState> {
        let guard = self.slot(space).lock();
        guard
            .as_ref()
            .filter(|cached| cached.revision == revision)
            .map(|cached| cached.state.clone())
    }

    /// Return the cached index state for the current revision, rebuilding it
    /// (serialised) when `search_rev` or `library_rev` moved on.
    async fn resolve_index(&self, space: MediaSpace) -> AppResult<IndexState> {
        let revision = self.current_revision().await?;
        if let Some(state) = self.cached(space, revision) {
            return Ok(state);
        }
        let _guard = self.build_lock.lock().await;
        // Re-read inside the lock: another search may have rebuilt while we
        // waited, or counters may have advanced again.
        let revision = self.current_revision().await?;
        if let Some(state) = self.cached(space, revision) {
            return Ok(state);
        }
        // Release the stale cached index before allocating its replacement so
        // peak RSS does not hold old and new indexes simultaneously. Lock is
        // dropped before deallocating `stale` and before any `.await`.
        // Concurrent readers already wait on `build_lock` for a matching rev.
        let stale = self.slot(space).lock().take();
        drop(stale);
        let budget_mib = self.config.search_index_budget_mib;
        let state = match nucleo_index::build_index(&self.db, space, budget_mib).await? {
            IndexBuild::Ready(index) => IndexState::Ready(Arc::new(index)),
            IndexBuild::OverBudget {
                estimate_bytes,
                budget_bytes,
            } => {
                tracing::warn!(
                    space = space.as_str(),
                    estimate_bytes,
                    budget_bytes,
                    "search index over memory budget; using FTS5"
                );
                IndexState::OverBudget
            }
        };
        self.slot(space).lock().replace(CachedIndex {
            revision,
            state: state.clone(),
        });
        Ok(state)
    }
}

/// `GET /api/v1/search?space=watch|read|all&q=...&limit=...`
pub async fn search_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    crate::http::extract::ApiQuery(query): crate::http::extract::ApiQuery<SearchQuery>,
) -> AppResult<Json<SearchResponse>> {
    let raw = query.q.unwrap_or_default();
    let limit = usize::try_from(crate::http::pagination::clamp_limit(
        query.limit,
        DEFAULT_SEARCH_LIMIT,
        MAX_SEARCH_LIMIT,
    ))
    .unwrap_or(DEFAULT_SEARCH_LIMIT as usize);
    let space_raw = query
        .space
        .unwrap_or_else(|| MediaSpace::Watch.as_str().to_owned());
    if space_raw.eq_ignore_ascii_case("all") {
        let response = state.search.search_all(&auth, &raw, limit).await?;
        return Ok(Json(response));
    }
    let space = MediaSpace::parse(&space_raw)
        .ok_or_else(|| AppError::validation("space must be 'watch', 'read', 'listen', or 'all'"))?;
    auth.require_scope(match space {
        MediaSpace::Watch => ApiKeyScope::ReadWatch,
        MediaSpace::Read => ApiKeyScope::ReadRead,
        MediaSpace::Listen => ApiKeyScope::ReadListen,
    })?;
    let response = state.search.search(&auth, space, &raw, limit).await?;
    Ok(Json(response))
}

/// Search routes.
pub fn router() -> Router<Arc<AppState>> {
    Router::new().route("/api/v1/search", get(search_handler))
}
