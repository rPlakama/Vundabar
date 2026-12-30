//! Space-scoped hybrid search DTOs (nucleo fuzzy + SQLite FTS5).

use serde::{Deserialize, Serialize};

use crate::library::MediaSpace;

/// Maximum search result limit shared by HTTP search, external bridge validation,
/// and airlock normalization.
pub const MAX_SEARCH_LIMIT: u32 = 50;

/// Search engine actually used for this response.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchMode {
    /// In-memory nucleo fuzzy index within the configured memory budget.
    Nucleo,
    /// SQLite FTS5 fallback when the fuzzy index is over budget or rebuilding.
    Fts,
}

/// One search hit, resolved to a client route.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchHit {
    pub space: MediaSpace,
    /// Watch item id, Watch series id, Read work id or Read series id.
    pub entry_id: i64,
    /// `film` | `episode` | `series` | `manga` | `comic` | `novel` | `book` | `ao3`
    pub kind: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    pub palette_seed: Option<u32>,
    pub library_id: i64,
    pub library_name: String,
    /// Client route (`/watch/item/1`, `/read/work/3`, ...).
    pub route: String,
    pub score: f32,
    /// Tags matched by `@tag` includes (for highlighting).
    pub matched_tags: Vec<String>,
}

/// Response for `GET /api/v1/search`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchResponse {
    pub space: MediaSpace,
    pub query: String,
    pub mode: SearchMode,
    /// Tags included by `@tag` / excluded by `!@tag`.
    pub include_tags: Vec<String>,
    pub exclude_tags: Vec<String>,
    pub results: Vec<SearchHit>,
    pub total: usize,
    /// True when the fuzzy index fell back to FTS because of the memory budget.
    pub fallback: bool,
    /// Non-fatal warning (e.g. index over budget).
    pub warning: Option<String>,
}

/// Parsed tag/free-text query (used by both search and the client).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedQuery {
    /// Free-text remainder with tag tokens stripped.
    pub text: String,
    /// `@tag` include terms (lowercased, de-duplicated).
    pub include_tags: Vec<String>,
    /// `!@tag` exclude terms (lowercased, de-duplicated).
    pub exclude_tags: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_hit_round_trips() {
        let hit = SearchHit {
            space: MediaSpace::Read,
            entry_id: 3,
            kind: "manga".into(),
            title: "Test Manga".into(),
            subtitle: Some("Author".into()),
            year: Some(2020),
            overview: None,
            poster_url: None,
            palette_seed: None,
            library_id: 2,
            library_name: "Manga".into(),
            route: "/read/work/3".into(),
            score: 0.9,
            matched_tags: vec!["isekai".into()],
        };
        let text = serde_json::to_string(&hit);
        assert!(text.is_ok());
        if let Ok(text) = text {
            let back: Result<SearchHit, _> = serde_json::from_str(&text);
            assert_eq!(back.ok(), Some(hit));
        }
    }
}
