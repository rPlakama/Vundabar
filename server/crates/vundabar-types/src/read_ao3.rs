//! AO3 Work Search DTOs and shared filter/parameter definitions.
//!
//! Re-exported from `vundabar_types::read` (and the crate root) so public paths
//! stay stable while keeping `read.rs` well under the modularity cap.

use serde::{Deserialize, Serialize};

/// Search parameters for AO3 works (`GET /api/v1/read/ao3/search`).
///
/// Numeric and date filter fields (`date`, `words`, `hits`, `kudos`, `comments`,
/// `bookmarks`) accept raw AO3 expression strings (exact numbers, ranges like
/// `1000-5000` or `2022-2024`, and comparison operators like `>10000`, `<500`,
/// `> 2 weeks ago`).
///
/// Multi-value tag fields (`fandom`, `characters`, `relationships`, `tag`,
/// `warnings`, `categories`) accept comma-separated values or repeated tokens.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ao3SearchQuery {
    /// `Any Field` (`work_search[query]`).
    #[serde(default)]
    pub q: Option<String>,
    /// `Title` (`work_search[title]`).
    #[serde(default)]
    pub title: Option<String>,
    /// `Creator` (`work_search[creators]`).
    #[serde(default)]
    pub creator: Option<String>,
    /// `Date` (`work_search[revised_at]`, e.g. `> 2 weeks ago`, `2022-2024`).
    #[serde(default)]
    pub date: Option<String>,
    /// `Completion status`: `""` (all) | `"true"` / `"complete"` | `"false"` / `"wip"`.
    #[serde(default)]
    pub complete: Option<String>,
    /// `Crossovers`: `""` (include) | `"false"` / `"exclude"` | `"true"` / `"only"`.
    #[serde(default)]
    pub crossover: Option<String>,
    /// `Single Chapter` one-shots filter (`work_search[single_chapter]=1`).
    #[serde(default)]
    pub single_chapter: Option<bool>,
    /// `Word Count` expression (`work_search[word_count]`).
    #[serde(default)]
    pub words: Option<String>,
    /// `Language` ID or code (`work_search[language_id]`, e.g. `"en"`, `"ptBR"`).
    #[serde(default)]
    pub language: Option<String>,
    /// `Fandoms` (`work_search[fandom_names]`, comma-separated).
    #[serde(default)]
    pub fandom: Option<String>,
    /// `Rating` (`work_search[rating_ids]`).
    #[serde(default)]
    pub rating: Option<String>,
    /// `Warnings` (`work_search[archive_warning_ids][]`, comma-separated).
    #[serde(default)]
    pub warnings: Option<String>,
    /// `Categories` (`work_search[category_ids][]`, comma-separated).
    #[serde(default)]
    pub categories: Option<String>,
    /// `Characters` (`work_search[character_names]`, comma-separated).
    #[serde(default)]
    pub characters: Option<String>,
    /// `Relationships` (`work_search[relationship_names]`, comma-separated).
    #[serde(default)]
    pub relationships: Option<String>,
    /// `Additional Tags` (`work_search[other_tag_names]`, comma-separated).
    #[serde(default)]
    pub tag: Option<String>,
    /// `Hits` expression (`work_search[hits]`).
    #[serde(default)]
    pub hits: Option<String>,
    /// `Kudos` expression (`work_search[kudos_count]`).
    #[serde(default)]
    pub kudos: Option<String>,
    /// `Comments` expression (`work_search[comments_count]`).
    #[serde(default)]
    pub comments: Option<String>,
    /// `Bookmarks` expression (`work_search[bookmarks_count]`).
    #[serde(default)]
    pub bookmarks: Option<String>,
    /// `Sort by` (`work_search[sort_column]`, empty / `best_match` => `_score`).
    #[serde(default)]
    pub sort: Option<String>,
    /// `Sort direction`: `desc` (default) | `asc`.
    #[serde(default)]
    pub sort_direction: Option<String>,
    #[serde(default)]
    pub page: Option<u32>,
    #[serde(default)]
    pub limit: Option<u32>,
}

impl Ao3SearchQuery {
    /// True when any work-search filter or sort criterion is set.
    #[must_use]
    pub fn has_any_filter(&self) -> bool {
        let non_empty = |v: &Option<String>| v.as_deref().is_some_and(|s| !s.trim().is_empty());
        non_empty(&self.q)
            || non_empty(&self.title)
            || non_empty(&self.creator)
            || non_empty(&self.date)
            || non_empty(&self.complete)
            || non_empty(&self.crossover)
            || self.single_chapter.unwrap_or(false)
            || non_empty(&self.words)
            || non_empty(&self.language)
            || non_empty(&self.fandom)
            || non_empty(&self.rating)
            || non_empty(&self.warnings)
            || non_empty(&self.categories)
            || non_empty(&self.characters)
            || non_empty(&self.relationships)
            || non_empty(&self.tag)
            || non_empty(&self.hits)
            || non_empty(&self.kudos)
            || non_empty(&self.comments)
            || non_empty(&self.bookmarks)
            || non_empty(&self.sort)
            || non_empty(&self.sort_direction)
    }
}
