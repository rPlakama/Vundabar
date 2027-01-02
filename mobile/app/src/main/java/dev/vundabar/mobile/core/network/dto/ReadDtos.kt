package dev.vundabar.mobile.core.network.dto

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
enum class ReadWorkKind(val wire: String) {
    @SerialName("manga")
    Manga("manga"),

    @SerialName("comic")
    Comic("comic"),

    @SerialName("novel")
    Novel("novel"),

    @SerialName("book")
    Book("book"),

    @SerialName("ao3")
    Ao3("ao3"),
    ;

    val label: String
        get() = when (this) {
            Manga -> "Manga"
            Comic -> "Comic"
            Novel -> "Novel"
            Book -> "Book"
            Ao3 -> "AO3"
        }
}

@Serializable
enum class ReadFormat(val wire: String) {
    @SerialName("cbz")
    Cbz("cbz"),

    @SerialName("cbr")
    Cbr("cbr"),

    @SerialName("cb7")
    Cb7("cb7"),

    @SerialName("pdf")
    Pdf("pdf"),

    @SerialName("djvu")
    Djvu("djvu"),

    @SerialName("epub")
    Epub("epub"),

    @SerialName("fb2")
    Fb2("fb2"),

    @SerialName("mobi")
    Mobi("mobi"),

    @SerialName("html")
    Html("html"),

    @SerialName("txt")
    Txt("txt"),

    @SerialName("docx")
    Docx("docx"),

    @SerialName("rtf")
    Rtf("rtf"),

    @SerialName("ao3")
    Ao3("ao3"),
    ;

    val readerKind: ReaderKind
        get() = when (this) {
            Cbz, Cbr, Cb7, Pdf, Djvu -> ReaderKind.FixedPage
            Epub, Fb2, Mobi, Html, Txt, Docx, Rtf, Ao3 -> ReaderKind.Reflowable
        }
}

@Serializable
enum class ReaderKind(val wire: String) {
    @SerialName("fixed_page")
    FixedPage("fixed_page"),

    @SerialName("reflowable")
    Reflowable("reflowable"),
}

/** Content-anchored reading progress. */
@Serializable
data class ReadProgressDto(
    @SerialName("work_id")
    val workId: Long = 0,
    @SerialName("chapter_idx")
    val chapterIdx: Long = 0,
    @SerialName("block_idx")
    val blockIdx: Long = 0,
    @SerialName("char_offset")
    val charOffset: Long = 0,
    val pct: Double = 0.0,
    @SerialName("page_idx")
    val pageIdx: Long = 0,
    @SerialName("updated_at")
    val updatedAt: Long = 0,
)

@Serializable
data class ReadProgressUpdate(
    @SerialName("chapter_idx")
    val chapterIdx: Long? = null,
    @SerialName("block_idx")
    val blockIdx: Long? = null,
    @SerialName("char_offset")
    val charOffset: Long? = null,
    val pct: Double? = null,
    @SerialName("page_idx")
    val pageIdx: Long? = null,
    @SerialName("client_updated_at")
    val clientUpdatedAt: Long? = null,
    @SerialName("force_reset")
    val forceReset: Boolean? = null,
)

/** Compact work card used by shelves, grids and search. */
@Serializable
data class ReadWorkCard(
    val id: Long,
    @SerialName("library_id")
    val libraryId: Long = 0,
    @SerialName("series_id")
    val seriesId: Long? = null,
    @SerialName("series_title")
    val seriesTitle: String? = null,
    val kind: ReadWorkKind = ReadWorkKind.Manga,
    val format: ReadFormat = ReadFormat.Cbz,
    @SerialName("reader_kind")
    val readerKind: ReaderKind = ReaderKind.FixedPage,
    val title: String = "",
    val author: String? = null,
    val year: Int? = null,
    val overview: String? = null,
    @SerialName("page_count")
    val pageCount: Long = 0,
    @SerialName("chapter_count")
    val chapterCount: Long = 0,
    @SerialName("word_count")
    val wordCount: Long = 0,
    @SerialName("palette_seed")
    val paletteSeed: Long? = null,
    @SerialName("cover_url")
    val coverUrl: String? = null,
    @SerialName("added_at")
    val addedAt: Long = 0,
    val progress: ReadProgressDto? = null,
    @SerialName("progress_pct")
    val progressPct: Double = 0.0,
    val liked: Boolean = false,
    val tags: List<String> = emptyList(),
) {
    val isFixedPage: Boolean get() = readerKind == ReaderKind.FixedPage
}

@Serializable
data class ReadSeriesSummary(
    val id: Long,
    @SerialName("library_id")
    val libraryId: Long = 0,
    val title: String = "",
    @SerialName("sort_title")
    val sortTitle: String = "",
    val year: Int? = null,
    val overview: String? = null,
    @SerialName("cover_url")
    val coverUrl: String? = null,
    @SerialName("palette_seed")
    val paletteSeed: Long? = null,
    @SerialName("work_count")
    val workCount: Long = 0,
    @SerialName("progress_pct")
    val progressPct: Double = 0.0,
    @SerialName("added_at")
    val addedAt: Long = 0,
    @SerialName("updated_at")
    val updatedAt: Long = 0,
)

@Serializable
data class ReadSeriesPage(
    val library: LibraryDto? = null,
    val series: List<ReadSeriesSummary> = emptyList(),
)

@Serializable
data class ReadChapterSummary(
    val index: Long = 0,
    val title: String = "",
    @SerialName("word_count")
    val wordCount: Long = 0,
    @SerialName("has_translation")
    val hasTranslation: Boolean = false,
)

@Serializable
data class ReadPageEntry(
    val index: Long = 0,
    val url: String = "",
    val width: Int? = null,
    val height: Int? = null,
)

@Serializable
data class PageManifestDto(
    @SerialName("work_id")
    val workId: Long = 0,
    @SerialName("reader_kind")
    val readerKind: ReaderKind = ReaderKind.FixedPage,
    val format: ReadFormat = ReadFormat.Cbz,
    @SerialName("page_count")
    val pageCount: Long = 0,
    val pages: List<ReadPageEntry> = emptyList(),
    val chapters: List<ReadChapterSummary> = emptyList(),
)

@Serializable
data class ReadChapterContent(
    @SerialName("work_id")
    val workId: Long = 0,
    val index: Long = 0,
    val title: String = "",
    val html: String = "",
    @SerialName("word_count")
    val wordCount: Long = 0,
    @SerialName("total_chapters")
    val totalChapters: Long = 0,
    @SerialName("resources_base")
    val resourcesBase: String? = null,
    val translated: Boolean = false,
    @SerialName("translated_lang")
    val translatedLang: String? = null,
    @SerialName("original_html")
    val originalHtml: String? = null,
)

@Serializable
data class NeighborsDto(
    @SerialName("prev_work")
    val prevWork: ReadWorkCard? = null,
    @SerialName("next_work")
    val nextWork: ReadWorkCard? = null,
    val index: Long = 0,
    val total: Long = 0,
) {
    val hasPrev: Boolean get() = prevWork != null
    val hasNext: Boolean get() = nextWork != null
}

@Serializable
data class BookmarkDto(
    val id: Long,
    @SerialName("work_id")
    val workId: Long = 0,
    @SerialName("chapter_idx")
    val chapterIdx: Long = 0,
    @SerialName("block_idx")
    val blockIdx: Long = 0,
    @SerialName("char_offset")
    val charOffset: Long = 0,
    val pct: Double = 0.0,
    val label: String = "",
    @SerialName("created_at")
    val createdAt: Long = 0,
)

@Serializable
data class CreateBookmarkRequest(
    @SerialName("chapter_idx")
    val chapterIdx: Long? = null,
    @SerialName("block_idx")
    val blockIdx: Long? = null,
    @SerialName("char_offset")
    val charOffset: Long? = null,
    val pct: Double? = null,
    val label: String? = null,
)

@Serializable
data class AnnotationDto(
    val id: Long,
    @SerialName("work_id")
    val workId: Long = 0,
    @SerialName("chapter_idx")
    val chapterIdx: Long = 0,
    @SerialName("start_block")
    val startBlock: Long = 0,
    @SerialName("start_char")
    val startChar: Long = 0,
    @SerialName("end_block")
    val endBlock: Long = 0,
    @SerialName("end_char")
    val endChar: Long = 0,
    val quote: String = "",
    val note: String = "",
    val color: String = "yellow",
    @SerialName("created_at")
    val createdAt: Long = 0,
    @SerialName("updated_at")
    val updatedAt: Long = 0,
)

@Serializable
data class CreateAnnotationRequest(
    @SerialName("chapter_idx")
    val chapterIdx: Long? = null,
    @SerialName("start_block")
    val startBlock: Long,
    @SerialName("start_char")
    val startChar: Long,
    @SerialName("end_block")
    val endBlock: Long,
    @SerialName("end_char")
    val endChar: Long,
    val quote: String,
    val note: String? = null,
    val color: String? = null,
)

@Serializable
data class UpdateAnnotationRequest(
    val note: String? = null,
    val color: String? = null,
)

/** Detail payload for `GET /api/v1/read/works/{id}`. */
@Serializable
data class ReadWorkDetail(
    val work: ReadWorkCard,
    val palette: PaletteSchemeDto? = null,
    val chapters: List<ReadChapterSummary> = emptyList(),
    val neighbors: NeighborsDto = NeighborsDto(),
    val bookmarks: List<BookmarkDto> = emptyList(),
    val annotations: List<AnnotationDto> = emptyList(),
    val collections: List<CollectionRef> = emptyList(),
    val series: ReadSeriesSummary? = null,
    val language: String? = null,
    @SerialName("source_path")
    val sourcePath: String? = null,
    @SerialName("metadata_source")
    val metadataSource: String? = null,
)

/** One library's horizontal row on Read home (Jellyfin-style). */
@Serializable
data class ReadLibraryShelf(
    val library: LibraryDto,
    val works: List<ReadWorkCard> = emptyList(),
)

/** Isolated Read Home shelves (`GET /api/v1/read/home`). */
@Serializable
data class ReadHomeDto(
    val libraries: List<LibraryDto> = emptyList(),
    @SerialName("continue_reading")
    val continueReading: List<ReadWorkCard> = emptyList(),
    @SerialName("recently_added")
    val recentlyAdded: List<ReadWorkCard> = emptyList(),
    @SerialName("library_shelves")
    val libraryShelves: List<ReadLibraryShelf> = emptyList(),
)

@Serializable
data class ReadWorksPage(
    val library: LibraryDto? = null,
    val works: List<ReadWorkCard> = emptyList(),
    val page: PageInfo = PageInfo(),
    @SerialName("next_cursor")
    val nextCursor: String? = null,
)

@Serializable
data class ReadFacetsDto(
    val tags: List<String> = emptyList(),
    val years: List<Int> = emptyList(),
    val authors: List<String> = emptyList(),
    val kinds: List<String> = emptyList(),
)

/** Query parameters for `GET /api/v1/read/libraries/{id}/works`. */
data class ReadWorksQuery(
    val sort: String? = null,
    val order: String? = null,
    val unread: Boolean? = null,
    val tag: String? = null,
    val author: String? = null,
    val kind: String? = null,
    val q: String? = null,
    val limit: Int? = null,
    val cursor: String? = null,
) {
    fun toQueryMap(): Map<String, String> = buildMap {
        putIfNotBlank("sort", sort)
        putIfNotBlank("order", order)
        unread?.let { put("unread", it.toString()) }
        putIfNotBlank("tag", tag)
        putIfNotBlank("author", author)
        putIfNotBlank("kind", kind)
        putIfNotBlank("q", q)
        limit?.let { put("limit", it.toString()) }
        putIfNotBlank("cursor", cursor)
    }
}

@Serializable
data class ReadSeriesDetail(
    val series: ReadSeriesSummary,
    val works: List<ReadWorkCard> = emptyList(),
    val palette: PaletteSchemeDto? = null,
    val collections: List<CollectionRef> = emptyList(),
    @SerialName("resume_work")
    val resumeWork: ReadWorkCard? = null,
)

@Serializable
data class ReadListDto(
    val works: List<ReadWorkCard> = emptyList(),
    val page: PageInfo = PageInfo(),
)

@Serializable
data class LikeRequest(
    val liked: Boolean,
)

// ---------------------------------------------------------------------------
// AO3 hub
// ---------------------------------------------------------------------------

@Serializable
data class Ao3SessionStatus(
    val configured: Boolean = false,
    val authenticated: Boolean = false,
    val username: String? = null,
    @SerialName("updated_at")
    val updatedAt: Long? = null,
    @SerialName("has_session")
    val hasSession: Boolean = false,
    val state: String = "logged_out",
    val pseuds: List<String> = emptyList(),
    @SerialName("verified_at")
    val verifiedAt: Long? = null,
    val source: String? = null,
    @SerialName("has_user_agent")
    val hasUserAgent: Boolean = false,
)

@Serializable
data class Ao3Cookie(
    val name: String,
    val value: String,
    val domain: String? = null,
)

@Serializable
data class Ao3HandoffRequest(
    val cookies: List<Ao3Cookie> = emptyList(),
    val payload: String? = null,
    @SerialName("user_agent")
    val userAgent: String? = null,
    @SerialName("username_hint")
    val usernameHint: String? = null,
    val mode: String? = null,
)

@Serializable
data class Ao3LoginRequest(
    val login: String,
    val password: String,
)

@Serializable
data class Ao3PingResponse(
    val status: Ao3SessionStatus,
    @SerialName("latency_ms")
    val latencyMs: Long = 0,
    val message: String? = null,
)

@Serializable
data class Ao3TokenResponse(
    val status: Ao3SessionStatus,
    val refreshed: Boolean = false,
)

/** Query parameters for `GET /api/v1/read/ao3/search` (full AO3 Work Search parity). */
data class Ao3SearchQuery(
    val q: String? = null,
    val title: String? = null,
    val creator: String? = null,
    val date: String? = null,
    val complete: String? = null,
    val crossover: String? = null,
    val singleChapter: Boolean? = null,
    val words: String? = null,
    val language: String? = null,
    val fandom: String? = null,
    val rating: String? = null,
    val warnings: String? = null,
    val categories: String? = null,
    val characters: String? = null,
    val relationships: String? = null,
    val tag: String? = null,
    val hits: String? = null,
    val kudos: String? = null,
    val comments: String? = null,
    val bookmarks: String? = null,
    val sort: String? = null,
    val sortDirection: String? = null,
    val page: Int? = null,
    val limit: Int? = null,
) {
    fun toQueryMap(): Map<String, String> = buildMap {
        putIfNotBlank("q", q)
        putIfNotBlank("title", title)
        putIfNotBlank("creator", creator)
        putIfNotBlank("date", date)
        putIfNotBlank("complete", complete)
        putIfNotBlank("crossover", crossover)
        if (singleChapter == true) put("single_chapter", "true")
        putIfNotBlank("words", words)
        putIfNotBlank("language", language)
        putIfNotBlank("fandom", fandom)
        putIfNotBlank("rating", rating)
        putIfNotBlank("warnings", warnings)
        putIfNotBlank("categories", categories)
        putIfNotBlank("characters", characters)
        putIfNotBlank("relationships", relationships)
        putIfNotBlank("tag", tag)
        putIfNotBlank("hits", hits)
        putIfNotBlank("kudos", kudos)
        putIfNotBlank("comments", comments)
        putIfNotBlank("bookmarks", bookmarks)
        putIfNotBlank("sort", sort)
        putIfNotBlank("sort_direction", sortDirection)
        page?.let { put("page", it.toString()) }
        limit?.let { put("limit", it.toString()) }
    }
}

@Serializable
data class Ao3WorkCard(
    @SerialName("ao3_id")
    val ao3Id: String = "",
    val title: String = "",
    val authors: List<String> = emptyList(),
    val fandoms: List<String> = emptyList(),
    val tags: List<String> = emptyList(),
    val summary: String? = null,
    val words: Long = 0,
    val chapters: Long = 0,
    val kudos: Long = 0,
    val rating: String? = null,
    val warnings: List<String> = emptyList(),
    val category: String? = null,
    @SerialName("updated_at")
    val updatedAt: String? = null,
    @SerialName("local_work_id")
    val localWorkId: Long? = null,
)

@Serializable
data class Ao3SearchResponse(
    val results: List<Ao3WorkCard> = emptyList(),
    val page: Int = 1,
    val total: Long? = null,
    val source: String = "cache",
    val warning: String? = null,
)

@Serializable
data class Ao3WorkDetail(
    val work: Ao3WorkCard,
    @SerialName("chapter_titles")
    val chapterTitles: List<String> = emptyList(),
    @SerialName("local_work_id")
    val localWorkId: Long? = null,
)

@Serializable
data class Ao3ImportRequest(
    @SerialName("target_language")
    val targetLanguage: String? = null,
)

@Serializable
data class Ao3ImportResponse(
    @SerialName("local_work_id")
    val localWorkId: Long = 0,
    val title: String = "",
    @SerialName("chapter_count")
    val chapterCount: Long = 0,
)

// ---------------------------------------------------------------------------
// Translation pipeline
// ---------------------------------------------------------------------------

@Serializable
enum class TranslationProvider(val wire: String) {
    @SerialName("libre_translate")
    LibreTranslate("libre_translate"),

    @SerialName("ctranslate2")
    Ctranslate2("ctranslate2"),

    @SerialName("ollama")
    Ollama("ollama"),

    @SerialName("openai")
    Openai("openai"),

    @SerialName("gemini")
    Gemini("gemini"),

    @SerialName("claude")
    Claude("claude"),
    ;

    val label: String
        get() = when (this) {
            LibreTranslate -> "LibreTranslate"
            Ctranslate2 -> "CTranslate2"
            Ollama -> "Ollama"
            Openai -> "OpenAI-compatible"
            Gemini -> "Gemini"
            Claude -> "Claude"
        }

    companion object {
        val all: List<TranslationProvider> = listOf(LibreTranslate, Ctranslate2, Ollama, Openai, Gemini, Claude)
    }
}

@Serializable
data class TranslationRouteDto(
    @SerialName("source_language")
    val sourceLanguage: String = "*",
    @SerialName("target_language")
    val targetLanguage: String = "",
    val provider: TranslationProvider = TranslationProvider.LibreTranslate,
    val endpoint: String = "",
    val model: String = "",
    val enabled: Boolean = true,
    @SerialName("api_key_configured")
    val apiKeyConfigured: Boolean = false,
    @SerialName("api_key")
    val apiKey: String? = null,
    @SerialName("clear_api_key")
    val clearApiKey: Boolean? = null,
) {
    override fun toString(): String =
        "TranslationRouteDto(sourceLanguage=$sourceLanguage, targetLanguage=$targetLanguage, provider=$provider, endpoint=$endpoint, model=$model, enabled=$enabled, apiKeyConfigured=$apiKeyConfigured, apiKey=${if (apiKey != null) "[redacted]" else "null"}, clearApiKey=$clearApiKey)"
}

@Serializable
data class TranslationPrefsDto(
    val provider: TranslationProvider = TranslationProvider.LibreTranslate,
    @SerialName("source_language")
    val sourceLanguage: String = "auto",
    @SerialName("target_language")
    val targetLanguage: String = "en",
    val model: String = "",
    val endpoint: String = "",
    @SerialName("api_key_configured")
    val apiKeyConfigured: Boolean = false,
    @SerialName("language_routes")
    val languageRoutes: List<TranslationRouteDto> = emptyList(),
)

@Serializable
data class TranslationPrefsUpdate(
    val provider: TranslationProvider? = null,
    @SerialName("source_language")
    val sourceLanguage: String? = null,
    @SerialName("target_language")
    val targetLanguage: String? = null,
    val model: String? = null,
    val endpoint: String? = null,
    @SerialName("api_key")
    val apiKey: String? = null,
    @SerialName("clear_api_key")
    val clearApiKey: Boolean? = null,
    @SerialName("language_routes")
    val languageRoutes: List<TranslationRouteDto>? = null,
) {
    override fun toString(): String =
        "TranslationPrefsUpdate(provider=$provider, sourceLanguage=$sourceLanguage, targetLanguage=$targetLanguage, model=$model, endpoint=$endpoint, apiKey=${if (apiKey != null) "[redacted]" else "null"}, clearApiKey=$clearApiKey, languageRoutes=$languageRoutes)"
}

@Serializable
enum class TranslationJobStatus(val wire: String) {
    @SerialName("queued")
    Queued("queued"),

    @SerialName("running")
    Running("running"),

    @SerialName("completed")
    Completed("completed"),

    @SerialName("failed")
    Failed("failed"),

    @SerialName("cancelled")
    Cancelled("cancelled"),
    ;

    val isTerminal: Boolean get() = this == Completed || this == Failed || this == Cancelled
}

@Serializable
data class TranslationJobDto(
    val id: String = "",
    @SerialName("work_id")
    val workId: Long = 0,
    @SerialName("work_title")
    val workTitle: String = "",
    @SerialName("chapter_idx")
    val chapterIdx: Long? = null,
    @SerialName("source_language")
    val sourceLanguage: String = "",
    @SerialName("target_language")
    val targetLanguage: String = "",
    val provider: TranslationProvider = TranslationProvider.LibreTranslate,
    val status: TranslationJobStatus = TranslationJobStatus.Queued,
    val progress: Long = 0,
    val total: Long = 0,
    val error: String? = null,
    @SerialName("created_at")
    val createdAt: Long = 0,
    @SerialName("updated_at")
    val updatedAt: Long = 0,
) {
    val fraction: Float
        get() = if (total <= 0) 0f else (progress.toFloat() / total.toFloat()).coerceIn(0f, 1f)
}

@Serializable
data class CreateTranslationJobRequest(
    @SerialName("work_id")
    val workId: Long,
    @SerialName("chapter_idx")
    val chapterIdx: Long? = null,
    @SerialName("source_language")
    val sourceLanguage: String? = null,
    @SerialName("target_language")
    val targetLanguage: String? = null,
    val provider: TranslationProvider? = null,
)

@Serializable
data class TranslationAuditDto(
    val id: Long = 0,
    @SerialName("work_id")
    val workId: Long? = null,
    @SerialName("chapter_idx")
    val chapterIdx: Long? = null,
    val provider: String = "",
    @SerialName("target_language")
    val targetLanguage: String = "",
    val chars: Long = 0,
    val cached: Boolean = false,
    val status: String = "",
    @SerialName("created_at")
    val createdAt: Long = 0,
)
