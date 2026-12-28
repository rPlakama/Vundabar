//! Shared wire DTOs for AO3 live tag search, tag autocomplete, local tag
//! caching (`ao3_known_tags`), and per-tag works browsing.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::read::Ao3WorkCard;

/// One AO3 tag entry (either locally cached in `ao3_known_tags` or fetched
/// live from AO3 autocomplete / tag search).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ao3TagEntry {
    pub name: String,
    /// Normalized tag kind: `fandom` | `relationship` | `character` | `freeform` | `tag` | `pseud`.
    pub kind: String,
    #[serde(default)]
    pub canonical: bool,
    #[serde(default)]
    pub canonical_name: Option<String>,
    #[serde(default)]
    pub work_count: Option<i64>,
    #[serde(default)]
    pub use_count: i64,
    /// Provenance: `autocomplete` | `tag_search` | `tag_works` | `search` | `work` | `import` | `observed`.
    #[serde(default)]
    pub source: String,
}

/// Query parameters for `GET /api/v1/read/ao3/autocomplete`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ao3AutocompleteQuery {
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub term: String,
    /// When `true`, bypass the local-first hit short-circuit and query AO3 live
    /// (still honoring the short-TTL query cache unless absent).
    #[serde(default)]
    pub live: Option<bool>,
    #[serde(default)]
    pub limit: Option<u32>,
}

/// Response for `GET /api/v1/read/ao3/autocomplete`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ao3AutocompleteResponse {
    pub term: String,
    pub kind: String,
    /// `"cache"` when served from local known tags / query cache, `"remote"` when fetched live from AO3.
    pub source: String,
    pub hits: Vec<Ao3TagEntry>,
    pub warning: Option<String>,
}

/// Query parameters for `GET /api/v1/read/ao3/known-tags` (pure local cache).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ao3KnownTagsQuery {
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
}

/// Response for `GET /api/v1/read/ao3/known-tags`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ao3KnownTagsResponse {
    pub tags: Vec<Ao3TagEntry>,
    pub total: i64,
    pub counts: BTreeMap<String, i64>,
}

/// Query parameters for `GET /api/v1/read/ao3/tags/search`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ao3TagSearchQuery {
    #[serde(default)]
    pub q: String,
    #[serde(default)]
    pub kind: Option<String>,
    /// When `true`, query AO3 live and harvest matching tags into the local cache.
    #[serde(default)]
    pub live: Option<bool>,
    #[serde(default)]
    pub limit: Option<u32>,
}

/// Response for `GET /api/v1/read/ao3/tags/search`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ao3TagSearchResponse {
    pub query: String,
    pub kind: Option<String>,
    /// `"cache"` when served locally, `"remote"` when fetched live from AO3.
    pub source: String,
    pub tags: Vec<Ao3TagEntry>,
    pub warning: Option<String>,
}

/// Query parameters for `GET /api/v1/read/ao3/tags/works` and
/// `GET /api/v1/read/ao3/tags/{tag}/works`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ao3TagWorksQuery {
    /// Target AO3 tag name (used by `GET /api/v1/read/ao3/tags/works?name=...`,
    /// which survives `/`, `.`, `?`, `#`, `&`, `*` across routers and proxies).
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub rating: Option<String>,
    #[serde(default)]
    pub sort: Option<String>,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub page: Option<u32>,
    #[serde(default)]
    pub limit: Option<u32>,
    /// When `true`, bypass the short-TTL tag-works cache and re-fetch from AO3.
    #[serde(default)]
    pub refresh: Option<bool>,
}

/// Response for `GET /api/v1/read/ao3/tags/{tag}/works`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ao3TagWorksResponse {
    pub tag: String,
    pub canonical_tag: Option<String>,
    pub results: Vec<Ao3WorkCard>,
    pub page: u32,
    pub total: Option<i64>,
    /// `"remote"` when fetched live from AO3, `"cache"` when served from local cache.
    pub source: String,
    pub warning: Option<String>,
}
