//! Read Space DTOs: Manga/Novels/Books, fixed-page & reflowable readers,
//! content-anchored progress, bookmarks, annotations, AO3 and translation.

use serde::{Deserialize, Serialize};

use crate::library::{CollectionRef, LibraryDto, PageInfo};
use crate::palette::PaletteScheme;

/// Logical kind of a Read work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadWorkKind {
    Manga,
    Comic,
    Novel,
    Book,
    Ao3,
}

impl ReadWorkKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manga => "manga",
            Self::Comic => "comic",
            Self::Novel => "novel",
            Self::Book => "book",
            Self::Ao3 => "ao3",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "manga" => Some(Self::Manga),
            "comic" => Some(Self::Comic),
            "novel" => Some(Self::Novel),
            "book" => Some(Self::Book),
            "ao3" => Some(Self::Ao3),
            _ => None,
        }
    }
}

/// Source format of a Read work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadFormat {
    Cbz,
    Cbr,
    Cb7,
    Pdf,
    Djvu,
    Epub,
    Fb2,
    Mobi,
    Html,
    Txt,
    Docx,
    Rtf,
    Ao3,
}

impl ReadFormat {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cbz => "cbz",
            Self::Cbr => "cbr",
            Self::Cb7 => "cb7",
            Self::Pdf => "pdf",
            Self::Djvu => "djvu",
            Self::Epub => "epub",
            Self::Fb2 => "fb2",
            Self::Mobi => "mobi",
            Self::Html => "html",
            Self::Txt => "txt",
            Self::Docx => "docx",
            Self::Rtf => "rtf",
            Self::Ao3 => "ao3",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "cbz" => Some(Self::Cbz),
            "cbr" => Some(Self::Cbr),
            "cb7" => Some(Self::Cb7),
            "pdf" => Some(Self::Pdf),
            "djvu" => Some(Self::Djvu),
            "epub" => Some(Self::Epub),
            "fb2" => Some(Self::Fb2),
            "mobi" => Some(Self::Mobi),
            "html" => Some(Self::Html),
            "txt" => Some(Self::Txt),
            "docx" => Some(Self::Docx),
            "rtf" => Some(Self::Rtf),
            "ao3" => Some(Self::Ao3),
            _ => None,
        }
    }
}

/// Reader engine family: fixed-page image canvas or reflowable CSS multi-column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReaderKind {
    FixedPage,
    Reflowable,
}

impl ReaderKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FixedPage => "fixed_page",
            Self::Reflowable => "reflowable",
        }
    }

    /// Whether the format is served as fixed page images.
    #[must_use]
    pub fn for_format(format: ReadFormat) -> Self {
        match format {
            ReadFormat::Cbz
            | ReadFormat::Cbr
            | ReadFormat::Cb7
            | ReadFormat::Pdf
            | ReadFormat::Djvu => Self::FixedPage,
            ReadFormat::Epub
            | ReadFormat::Fb2
            | ReadFormat::Mobi
            | ReadFormat::Html
            | ReadFormat::Txt
            | ReadFormat::Docx
            | ReadFormat::Rtf
            | ReadFormat::Ao3 => Self::Reflowable,
        }
    }
}

/// Content-anchored reading progress (`read_progress`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadProgressDto {
    pub work_id: i64,
    pub chapter_idx: i64,
    pub block_idx: i64,
    pub char_offset: i64,
    /// Fraction of the work completed, `0.0..=1.0`.
    pub pct: f64,
    pub page_idx: i64,
    pub updated_at: i64,
}

/// Payload for `POST /api/v1/read/works/:id/progress`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadProgressUpdate {
    #[serde(default)]
    pub chapter_idx: Option<i64>,
    #[serde(default)]
    pub block_idx: Option<i64>,
    #[serde(default)]
    pub char_offset: Option<i64>,
    #[serde(default)]
    pub pct: Option<f64>,
    #[serde(default)]
    pub page_idx: Option<i64>,
    /// Optional client timestamp (Unix ms) for offline sync conflict checks;
    /// updates older than the server's stored `updated_at` are ignored unless
    /// `force_reset` is `true`.
    #[serde(default)]
    pub client_updated_at: Option<i64>,
    /// Explicitly allow resetting/overwriting newer server progress.
    #[serde(default)]
    pub force_reset: Option<bool>,
}

/// Compact work card used by shelves, grids and search.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadWorkCard {
    pub id: i64,
    pub library_id: i64,
    pub series_id: Option<i64>,
    pub series_title: Option<String>,
    pub kind: ReadWorkKind,
    pub format: ReadFormat,
    pub reader_kind: ReaderKind,
    pub title: String,
    pub author: Option<String>,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub page_count: i64,
    pub chapter_count: i64,
    pub word_count: i64,
    pub palette_seed: Option<u32>,
    pub cover_url: Option<String>,
    pub added_at: i64,
    pub progress: Option<ReadProgressDto>,
    /// `0..100` reading completion for progress bars.
    pub progress_pct: f64,
    pub liked: bool,
    pub tags: Vec<String>,
}

/// Series summary (manga/novel series).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadSeriesSummary {
    pub id: i64,
    pub library_id: i64,
    pub title: String,
    pub sort_title: String,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub cover_url: Option<String>,
    pub palette_seed: Option<u32>,
    pub work_count: i64,
    #[serde(default)]
    pub progress_pct: f64,
    pub added_at: i64,
    pub updated_at: i64,
}

/// Chapter entry for reflowable works.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadChapterSummary {
    pub index: i64,
    pub title: String,
    pub word_count: i64,
    pub has_translation: bool,
}

/// Fixed-page entry in the page manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadPageEntry {
    pub index: i64,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<i32>,
}

/// Page manifest returned by `GET /api/v1/read/works/:id/pages`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageManifestDto {
    pub work_id: i64,
    pub reader_kind: ReaderKind,
    pub format: ReadFormat,
    pub page_count: i64,
    pub pages: Vec<ReadPageEntry>,
    pub chapters: Vec<ReadChapterSummary>,
}

/// Chapter content for reflowable readers (`GET /api/v1/read/works/:id/chapters/:idx`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadChapterContent {
    pub work_id: i64,
    pub index: i64,
    pub title: String,
    pub html: String,
    pub word_count: i64,
    pub total_chapters: i64,
    /// Base URL for relative resources (EPUB images/css), when any.
    pub resources_base: Option<String>,
    /// True when a cached translation exists for the requested language.
    pub translated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translated_lang: Option<String>,
    /// Original (source) chapter content when `translated` is true and the
    /// client asked for `?original=1`; otherwise `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_html: Option<String>,
}

/// Neighbor works for seamless multi-volume chaining.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NeighborsDto {
    pub prev_work: Option<ReadWorkCard>,
    pub next_work: Option<ReadWorkCard>,
    /// Ordering index of the current work within the library sequence.
    pub index: i64,
    pub total: i64,
}

/// Bookmark at a content anchor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BookmarkDto {
    pub id: i64,
    pub work_id: i64,
    pub chapter_idx: i64,
    pub block_idx: i64,
    pub char_offset: i64,
    pub pct: f64,
    pub label: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreateBookmarkRequest {
    #[serde(default)]
    pub chapter_idx: Option<i64>,
    #[serde(default)]
    pub block_idx: Option<i64>,
    #[serde(default)]
    pub char_offset: Option<i64>,
    #[serde(default)]
    pub pct: Option<f64>,
    #[serde(default)]
    pub label: Option<String>,
}

/// Highlight/annotation anchored to text ranges.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnnotationDto {
    pub id: i64,
    pub work_id: i64,
    pub chapter_idx: i64,
    pub start_block: i64,
    pub start_char: i64,
    pub end_block: i64,
    pub end_char: i64,
    pub quote: String,
    pub note: String,
    pub color: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreateAnnotationRequest {
    #[serde(default)]
    pub chapter_idx: Option<i64>,
    pub start_block: i64,
    pub start_char: i64,
    pub end_block: i64,
    pub end_char: i64,
    pub quote: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpdateAnnotationRequest {
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
}

/// Detail payload for `GET /api/v1/read/works/:id`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadWorkDetail {
    pub work: ReadWorkCard,
    pub palette: Option<PaletteScheme>,
    pub chapters: Vec<ReadChapterSummary>,
    pub neighbors: NeighborsDto,
    pub bookmarks: Vec<BookmarkDto>,
    pub annotations: Vec<AnnotationDto>,
    pub collections: Vec<CollectionRef>,
    pub series: Option<ReadSeriesSummary>,
    pub language: Option<String>,
    pub source_path: Option<String>,
    pub metadata_source: Option<String>,
}

/// Read home shelves (`GET /api/v1/read/home`).
/// One library's horizontal row on Read home / libraries views.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadLibraryShelf {
    pub library: LibraryDto,
    pub works: Vec<ReadWorkCard>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadHomeDto {
    pub libraries: Vec<LibraryDto>,
    pub continue_reading: Vec<ReadWorkCard>,
    pub recently_added: Vec<ReadWorkCard>,
    #[serde(default)]
    pub library_shelves: Vec<ReadLibraryShelf>,
}

/// Read library series listing (`GET /api/v1/read/libraries/:id/series`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadSeriesPage {
    pub library: LibraryDto,
    pub series: Vec<ReadSeriesSummary>,
}

/// Query parameters for `GET /api/v1/read/libraries/:id/series`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadSeriesQuery {
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub tag: Option<String>,
}

/// Read library listing (`GET /api/v1/read/libraries/:id/works`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadWorksPage {
    pub library: LibraryDto,
    pub works: Vec<ReadWorkCard>,
    pub page: PageInfo,
    pub next_cursor: Option<String>,
}

/// Facets for a Read library.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadFacetsDto {
    pub tags: Vec<String>,
    pub years: Vec<i32>,
    pub authors: Vec<String>,
    pub kinds: Vec<String>,
}

/// Query parameters for `GET /api/v1/read/libraries/:id/works`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadWorksQuery {
    #[serde(default)]
    pub sort: Option<String>,
    #[serde(default)]
    pub order: Option<String>,
    #[serde(default)]
    pub unread: Option<bool>,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub cursor: Option<String>,
}

/// Series detail (`GET /api/v1/read/series/:id`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadSeriesDetail {
    pub series: ReadSeriesSummary,
    pub works: Vec<ReadWorkCard>,
    pub palette: Option<PaletteScheme>,
    pub collections: Vec<CollectionRef>,
    /// Work to resume (most recent progress), or the first work.
    pub resume_work: Option<ReadWorkCard>,
}

/// User read list (`/read/likes`, `/read/history`, `/read/continue`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadListDto {
    pub works: Vec<ReadWorkCard>,
    pub page: PageInfo,
}

/// Request body for like toggles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LikeRequest {
    pub liked: bool,
}

// ---------------------------------------------------------------------------
// AO3 (Read Space extended tab)
// ---------------------------------------------------------------------------

/// AO3 session status (`GET /api/v1/read/ao3/session`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ao3SessionStatus {
    pub configured: bool,
    pub authenticated: bool,
    pub username: Option<String>,
    pub updated_at: Option<i64>,
    /// True when the current account has a stored AO3 session row.
    #[serde(default)]
    pub has_session: bool,
    /// 5-state lifecycle: `imported` | `active` | `logged_out` | `session_incomplete` | `blocked`.
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub pseuds: Vec<String>,
    #[serde(default)]
    pub verified_at: Option<i64>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub has_user_agent: bool,
}

/// One browser cookie imported through the handoff route.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ao3Cookie {
    pub name: String,
    pub value: String,
    #[serde(default)]
    pub domain: Option<String>,
}

/// Request for `POST /api/v1/read/ao3/session/handoff` or `/session/cookies`.
/// Accepts either structured `cookies` (legacy) or a raw `payload` (Copy as
/// cURL, Cookie-Editor/StoredSession JSON, Netscape cookies.txt, or Cookie header).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Ao3HandoffRequest {
    #[serde(default)]
    pub cookies: Vec<Ao3Cookie>,
    #[serde(default)]
    pub payload: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub username_hint: Option<String>,
    #[serde(default)]
    pub user_agent: Option<String>,
}

/// Request for `POST /api/v1/read/ao3/session/login`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ao3LoginRequest {
    pub login: String,
    pub password: String,
}

impl std::fmt::Debug for Ao3LoginRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ao3LoginRequest")
            .field("login", &self.login)
            .field("password", &"[redacted]")
            .finish()
    }
}

/// Response for `POST /api/v1/read/ao3/session/ping`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ao3PingResponse {
    pub status: Ao3SessionStatus,
    pub latency_ms: u64,
    pub message: String,
}

/// Response for `POST /api/v1/read/ao3/session/token`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ao3TokenResponse {
    pub status: Ao3SessionStatus,
    pub refreshed: bool,
}

/// Search parameters for AO3 works.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ao3SearchQuery {
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub fandom: Option<String>,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub rating: Option<String>,
    #[serde(default)]
    pub sort: Option<String>,
    #[serde(default)]
    pub page: Option<u32>,
    #[serde(default)]
    pub limit: Option<u32>,
}

/// Remote AO3 work card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ao3WorkCard {
    /// AO3 numeric work id (string so it travels unmodified).
    pub ao3_id: String,
    pub title: String,
    pub authors: Vec<String>,
    pub fandoms: Vec<String>,
    pub tags: Vec<String>,
    pub summary: Option<String>,
    pub words: i64,
    pub chapters: i64,
    pub kudos: i64,
    pub rating: Option<String>,
    pub warnings: Vec<String>,
    pub category: Option<String>,
    pub updated_at: Option<String>,
    /// Local `read_works.id` when the work has been imported/cached.
    pub local_work_id: Option<i64>,
}

/// AO3 search/browse response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ao3SearchResponse {
    pub results: Vec<Ao3WorkCard>,
    pub page: u32,
    pub total: Option<i64>,
    /// `"remote"` when fetched from AO3, `"cache"` when served from cached works.
    pub source: String,
    pub warning: Option<String>,
}

/// AO3 work detail (with chapter list) for the detail/hub view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ao3WorkDetail {
    pub work: Ao3WorkCard,
    pub chapter_titles: Vec<String>,
    pub local_work_id: Option<i64>,
}

/// Request for importing an AO3 work into the local Read catalog.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ao3ImportRequest {
    #[serde(default)]
    pub target_language: Option<String>,
}

/// Result of importing/caching an AO3 work.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ao3ImportResponse {
    pub local_work_id: i64,
    pub title: String,
    pub chapter_count: i64,
}

// ---------------------------------------------------------------------------
// Translation pipeline
// ---------------------------------------------------------------------------

/// Supported translation backends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationProvider {
    LibreTranslate,
    Ctranslate2,
    Ollama,
    Openai,
    Gemini,
    Claude,
}

impl TranslationProvider {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LibreTranslate => "libre_translate",
            Self::Ctranslate2 => "ctranslate2",
            Self::Ollama => "ollama",
            Self::Openai => "openai",
            Self::Gemini => "gemini",
            Self::Claude => "claude",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "libre_translate" | "libretranslate" => Some(Self::LibreTranslate),
            "ctranslate2" => Some(Self::Ctranslate2),
            "ollama" => Some(Self::Ollama),
            "openai" => Some(Self::Openai),
            "gemini" => Some(Self::Gemini),
            "claude" => Some(Self::Claude),
            _ => None,
        }
    }
}

/// Translation preferences (per-account).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranslationPrefsDto {
    pub provider: TranslationProvider,
    pub source_language: String,
    pub target_language: String,
    pub model: String,
    /// Provider endpoint base URL (operator/account configurable; may be local).
    pub endpoint: String,
    /// True when an API key is stored (the key itself is never returned).
    pub api_key_configured: bool,
}

/// Body for `PUT /api/v1/read/translations/prefs`; omitted fields keep their
/// current value; `api_key` is write-only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationPrefsUpdate {
    #[serde(default)]
    pub provider: Option<TranslationProvider>,
    #[serde(default)]
    pub source_language: Option<String>,
    #[serde(default)]
    pub target_language: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub endpoint: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub clear_api_key: Option<bool>,
}

/// Status of a translation job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationJobStatus {
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
}

/// Translation job DTO.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranslationJobDto {
    pub id: String,
    pub work_id: i64,
    pub work_title: String,
    pub chapter_idx: Option<i64>,
    pub source_language: String,
    pub target_language: String,
    pub provider: TranslationProvider,
    pub status: TranslationJobStatus,
    pub progress: i64,
    pub total: i64,
    pub error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Request for `POST /api/v1/read/translations/jobs`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreateTranslationJobRequest {
    pub work_id: i64,
    /// Translate one chapter; `None` means every chapter of the work.
    #[serde(default)]
    pub chapter_idx: Option<i64>,
    #[serde(default)]
    pub source_language: Option<String>,
    #[serde(default)]
    pub target_language: Option<String>,
    #[serde(default)]
    pub provider: Option<TranslationProvider>,
}

/// Audit entry for provider calls (`GET /api/v1/read/translations/audit`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranslationAuditDto {
    pub id: i64,
    pub work_id: Option<i64>,
    pub chapter_idx: Option<i64>,
    pub provider: String,
    pub target_language: String,
    pub chars: i64,
    pub cached: bool,
    pub status: String,
    pub created_at: i64,
}

#[path = "read_identify.rs"]
mod read_identify;
pub use read_identify::*;

#[cfg(test)]
#[path = "read_tests.rs"]
mod tests;
