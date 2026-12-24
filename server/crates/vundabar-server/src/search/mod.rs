//! Space-scoped hybrid search: an in-memory `nucleo` fuzzy catalog within the
//! configured memory budget, with a SQLite FTS5 fallback, `@tag` / `!@tag`
//! filtering and strict ACL/space isolation.
//!
//! * [`query`] parses `@tag` / `!@tag` / quoted multi-word tags out of the
//!   query string and tokenises the free-text remainder.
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
//! Budget source: `Config::search_index_budget_mib` (YAML
//! `search_index_budget_mib` / `VUNDABAR_SEARCH_BUDGET_MIB`; default 64 MiB).
//! The admin-editable `server_settings` mirror is intentionally not consulted
//! for live index sizing — the configured budget is fixed for the process.
//!
//! `GET /api/v1/search?space=watch|read&q=...&limit=...` (default limit 24,
//! clamped to `1..=50`; default space `watch`).

pub mod fts;
pub mod nucleo_index;
pub mod query;
mod sql;

use std::sync::Arc;

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use parking_lot::Mutex as SyncMutex;
use serde::Deserialize;
use tokio::sync::Mutex as AsyncMutex;
use vundabar_types::{ApiKeyScope, MediaSpace, SearchMode, SearchResponse};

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
/// Upper bound for `limit` (also enforced by `SearchService::search`).
const MAX_SEARCH_LIMIT: u32 = 50;

/// Query string parameters for `GET /api/v1/search`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SearchQuery {
    /// `watch` (default) or `read`.
    #[serde(default)]
    pub space: Option<String>,
    /// Raw query supporting `@tag`, `!@tag`, quoted tags and free text.
    #[serde(default)]
    pub q: Option<String>,
    /// Page size, clamped to `1..=50` (default 24).
    #[serde(default)]
    pub limit: Option<u32>,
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
    /// Serialises lazy (re)builds so concurrent searches do not each build.
    build_lock: AsyncMutex<()>,
}

impl SearchService {
    /// Construct the service (indexes build lazily on first search).
    #[must_use]
    pub fn new(config: &Config, db: Arc<Db>, events: Arc<EventBus>) -> Self {
        Self {
            config: Arc::new(config.clone()),
            db,
            _events: events,
            watch_slot: SyncMutex::new(None),
            read_slot: SyncMutex::new(None),
            build_lock: AsyncMutex::new(()),
        }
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
        })?;
        let limit = limit.clamp(1, MAX_SEARCH_LIMIT as usize);
        let parsed = parse_query(raw_query);
        let library_ids = accessible_library_ids(&self.db, auth, space).await?;
        let state = self.resolve_index(space).await?;

        let results = match &state {
            IndexState::Ready(index) => {
                let index = Arc::clone(index);
                let parsed_for_worker = parsed.clone();
                let allowed = library_ids;
                tokio::task::spawn_blocking(move || {
                    nucleo_index::search(index.as_ref(), &parsed_for_worker, &allowed, limit)
                })
                .await
                .map_err(|err| AppError::internal(format!("search worker failed: {err}")))?
            }
            IndexState::OverBudget => {
                fts::search_fts(&self.db, space, &parsed, &library_ids, limit).await?
            }
        };

        let (mode, fallback, warning) = match state {
            IndexState::Ready(_) => (SearchMode::Nucleo, false, None),
            IndexState::OverBudget => (SearchMode::Fts, true, Some(OVER_BUDGET_WARNING.to_owned())),
        };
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

    fn slot(&self, space: MediaSpace) -> &SyncMutex<Option<CachedIndex>> {
        match space {
            MediaSpace::Watch => &self.watch_slot,
            MediaSpace::Read => &self.read_slot,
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

/// `GET /api/v1/search?space=watch|read&q=...&limit=...`
pub async fn search_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    crate::http::extract::ApiQuery(query): crate::http::extract::ApiQuery<SearchQuery>,
) -> AppResult<Json<SearchResponse>> {
    let space_raw = query
        .space
        .unwrap_or_else(|| MediaSpace::Watch.as_str().to_owned());
    let space = MediaSpace::parse(&space_raw)
        .ok_or_else(|| AppError::validation("space must be 'watch' or 'read'"))?;
    auth.require_scope(match space {
        MediaSpace::Watch => ApiKeyScope::ReadWatch,
        MediaSpace::Read => ApiKeyScope::ReadRead,
    })?;
    let raw = query.q.unwrap_or_default();
    let limit = usize::try_from(
        query
            .limit
            .unwrap_or(DEFAULT_SEARCH_LIMIT)
            .clamp(1, MAX_SEARCH_LIMIT),
    )
    .unwrap_or(DEFAULT_SEARCH_LIMIT as usize);
    let response = state.search.search(&auth, space, &raw, limit).await?;
    Ok(Json(response))
}

/// Search routes.
pub fn router() -> Router<Arc<AppState>> {
    Router::new().route("/api/v1/search", get(search_handler))
}
