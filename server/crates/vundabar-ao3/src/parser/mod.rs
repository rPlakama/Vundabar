//! Tolerant HTML parsing for AO3 search result lists, work pages and chapter
//! pages, built on `scraper`.
//!
//! AO3 markup changes over time and the mock/audit contract uses a reduced
//! shape, so every extraction tries a list of plausible selectors and falls
//! back to heuristics (work id from `li.work-<id>` classes, the item `id`, or
//! the first `/works/<id>` link). Chapter content is sanitized with `ammonia`
//! before it ever reaches `chapter_cache`: scripts, styles, event handlers and
//! `javascript:` URLs are removed while ordinary prose markup survives.
//!
//! Clean-room: original implementation driven by the documented AO3 page
//! shapes in `docs/impl-contract.md`; no code from reference clones.

mod chapters;
mod helpers;
mod html;
mod search;
mod work;

use vundabar_types::Ao3WorkCard;

pub use chapters::parse_chapter_page;
pub(crate) use chapters::parse_chapter_page_doc;
pub use html::{count_words, html_to_text, sanitize_html};
pub(crate) use search::parse_search_results_doc;
pub use search::{parse_search_results, work_id_from_href};
pub use work::parse_work_page;
pub(crate) use work::parse_work_page_doc;

/// One chapter link discovered on a work page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterLink {
    /// Human-readable chapter title (leading `"1. "` numbering stripped).
    pub title: String,
    /// Value of the path segment after `/works/<id>/chapters/` (AO3 chapter id,
    /// or the chapter ordinal in the mock contract).
    pub chapter_ref: String,
}

/// Parsed work page: card metadata + chapter links + language.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedWorkPage {
    pub work: Ao3WorkCard,
    /// Published chapter links in page order; empty for single-chapter works.
    pub chapters: Vec<ChapterLink>,
    /// Work language when the page exposes it (`dd.language`).
    pub language: Option<String>,
}

/// Parsed + sanitized chapter content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedChapter {
    pub title: String,
    pub html: String,
    pub word_count: i64,
}

/// Page-shape failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    #[error("page did not contain a work title")]
    MissingTitle,
    #[error("page did not contain chapter content")]
    MissingChapterContent,
}
