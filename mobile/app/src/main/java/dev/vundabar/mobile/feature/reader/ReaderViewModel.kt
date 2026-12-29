package dev.vundabar.mobile.feature.reader

import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.vundabar.mobile.core.network.ApiException
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.BookmarkDto
import dev.vundabar.mobile.core.network.dto.CreateBookmarkRequest
import dev.vundabar.mobile.core.network.dto.NeighborsDto
import dev.vundabar.mobile.core.network.dto.PageManifestDto
import dev.vundabar.mobile.core.network.dto.ReadChapterContent
import dev.vundabar.mobile.core.network.dto.ReadChapterSummary
import dev.vundabar.mobile.core.network.dto.ReadProgressDto
import dev.vundabar.mobile.core.network.dto.ReadProgressUpdate
import dev.vundabar.mobile.core.network.dto.ReadWorkCard
import dev.vundabar.mobile.core.network.dto.ReadWorkDetail
import dev.vundabar.mobile.core.network.dto.ReaderKind
import dev.vundabar.mobile.core.sync.OfflineStore
import dev.vundabar.mobile.core.sync.ProgressBatchPolicy
import dev.vundabar.mobile.core.sync.ProgressReconciler
import dev.vundabar.mobile.core.sync.ProgressResolution
import dev.vundabar.mobile.core.sync.ProgressSyncManager
import dev.vundabar.mobile.core.sync.QueuedProgressCodec
import dev.vundabar.mobile.core.sync.SyncDecision
import dev.vundabar.mobile.core.sync.SyncSpace
import dev.vundabar.mobile.feature.reader.novel.ChapterHtmlParser
import dev.vundabar.mobile.feature.reader.novel.NovelAnchor
import dev.vundabar.mobile.feature.reader.novel.NovelBlock
import dev.vundabar.mobile.feature.reader.novel.NovelPage
import dev.vundabar.mobile.feature.reader.novel.NovelPaginator
import javax.inject.Inject
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/** A deferred navigation to an adjacent work (seamless multi-volume chaining). */
data class NeighborTarget(val workId: Long, val atEnd: Boolean)

data class ReaderUiState(
    val loading: Boolean = true,
    val error: String? = null,
    val work: ReadWorkCard? = null,
    val detail: ReadWorkDetail? = null,
    val manifest: PageManifestDto? = null,
    val neighbors: NeighborsDto = NeighborsDto(),
    val chapters: List<ReadChapterSummary> = emptyList(),
    val chapterIdx: Long = 0L,
    val chapterContent: ReadChapterContent? = null,
    val blocks: List<NovelBlock> = emptyList(),
    val chapterLoading: Boolean = false,
    val chapterError: String? = null,
    /** Downloaded page files keyed by page index (offline fixed-page reading). */
    val pageFiles: Map<Long, String> = emptyMap(),
    val offline: Boolean = false,
    val bookmarks: List<BookmarkDto> = emptyList(),
    val showTranslated: Boolean = false,
    val translationAvailable: Boolean = false,
    val targetLanguage: String = "",
    val downloaded: Boolean = false,
    /** Incremented whenever the reader should jump (chapter change, resume, bookmark). */
    val navigationTick: Int = 0,
    val jumpToEnd: Boolean = false,
    val pendingAnchor: NovelAnchor? = null,
    val jumpPage: Int? = null,
    val canPrev: Boolean = true,
    val canNext: Boolean = true,
    val message: String? = null,
    val navigateTarget: NeighborTarget? = null,
) {
    val readerKind: ReaderKind get() = work?.readerKind ?: ReaderKind.Reflowable
    val isFixedPage: Boolean get() = readerKind == ReaderKind.FixedPage
}

/**
 * Shared reader ViewModel for fixed-page (manga/comic) and reflowable
 * (novel/book/AO3) works:
 * - loads work detail + manifest (network, falling back to offline cache);
 * - loads chapter HTML → semantic blocks and caches it for offline reading;
 * - tracks resume anchors (pending offline queue overrides stale server progress);
 * - reports content-anchored progress (throttled by page) through
 *   [ProgressSyncManager] so offline reading queues and reconciles;
 * - multi-volume chaining through `/read/works/{id}/neighbors` (backward pull
 *   lands at the END of the previous work, forward pull at the START of the next);
 * - bookmarks (novel) and Original/Translated chapter toggle.
 */
@HiltViewModel
class ReaderViewModel @Inject constructor(
    savedStateHandle: SavedStateHandle,
    private val api: VundabarApi,
    private val offlineStore: OfflineStore,
    private val sync: ProgressSyncManager,
) : ViewModel() {
    val workId: Long = savedStateHandle.get<Long>("workId") ?: 0L
    private val requestedAtEnd: Boolean = savedStateHandle.get<Boolean>("atEnd") ?: false
    private val requestedChapter: Int = savedStateHandle.get<Int>("chapter") ?: -1

    private val _state = MutableStateFlow(ReaderUiState())
    val state: StateFlow<ReaderUiState> = _state.asStateFlow()

    private var lastReportedPage: Int = -1
    private var lastReportedChapter: Long = -1L
    private var lastReportedBlock: Int = -1
    private var lastReportedCharOffset: Int = -1
    private var pendingReadUpdate: ReadProgressUpdate? = null
    private var readTurnsSinceFlush: Int = 0
    private var lastReadFlushAtMs: Long = 0L
    private var suppressNextAnchorReport: Boolean = false
    private var loadChapterJob: Job? = null

    init {
        viewModelScope.launch {
            sync.resolutions.collect { resolution ->
                if (resolution is ProgressResolution.ReadServerOverwrote && resolution.entryId == workId) {
                    applyServerOverwrite(resolution.progress)
                }
            }
        }
        load()
    }

    fun load() {
        loadChapterJob?.cancel()
        _state.value = ReaderUiState(loading = true)
        viewModelScope.launch {
            var offline = false
            val detail: ReadWorkDetail? = try {
                api.readWork(workId)
            } catch (e: ApiException) {
                if (e.isNotFound) {
                    _state.value = ReaderUiState(loading = false, error = "This work no longer exists in the library.")
                    return@launch
                }
                offline = true
                offlineStore.cachedWorkDetail(workId)
            }
            if (detail == null) {
                _state.value = ReaderUiState(
                    loading = false,
                    error = "Can't reach the server and this work isn't downloaded for offline reading.",
                )
                return@launch
            }
            val manifest: PageManifestDto? = try {
                api.pageManifest(workId)
            } catch (e: ApiException) {
                if (e.isNotFound) null else offlineStore.cachedManifest(workId)
            }
            val fixed = detail.work.readerKind == ReaderKind.FixedPage
            val chapters = manifest?.chapters?.takeIf { it.isNotEmpty() } ?: detail.chapters
            val neighbors = detail.neighbors
            val pendingEntry = runCatching {
                offlineStore.latestQueuedReadEntry(workId)
            }.getOrNull()
            val pending = pendingEntry?.let { QueuedProgressCodec.decodeRead(it.payloadJson) }
            val serverProgress = detail.work.progress
            val pendingIsNewer = pendingEntry != null && pending != null &&
                ProgressReconciler.decide(
                    queuedAtMs = pendingEntry.queuedAt,
                    serverUpdatedAtMs = serverProgress?.updatedAt ?: 0L,
                ) == SyncDecision.PostQueued
            if (pendingEntry != null && pending != null && !pendingIsNewer) {
                runCatching {
                    offlineStore.removePendingIfNotNewer(SyncSpace.Read, workId, pendingEntry.queuedAt)
                    sync.refreshPendingCount()
                }
            }
            val downloaded = runCatching { offlineStore.isDownloaded(workId) }.getOrDefault(false)
            val pageFiles = if (fixed) runCatching { offlineStore.pageFileMap(workId) }.getOrDefault(emptyMap()) else emptyMap()
            val prefs = runCatching { api.translationPrefs() }.getOrNull()
            val targetLanguage = prefs?.targetLanguage.orEmpty()
            pendingReadUpdate = null
            readTurnsSinceFlush = 0
            lastReadFlushAtMs = System.currentTimeMillis()
            suppressNextAnchorReport = false

            if (fixed) {
                val pageCount = manifest?.pageCount ?: 0L
                val resumePage = (if (pendingIsNewer) pending.pageIdx else serverProgress?.pageIdx)?.toInt() ?: 0
                val jump = when {
                    requestedAtEnd -> (pageCount - 1).coerceAtLeast(0).toInt()
                    resumePage > 0 -> resumePage.coerceIn(0, (pageCount - 1).coerceAtLeast(0).toInt())
                    else -> 0
                }
                lastReportedChapter = 0L
                lastReportedBlock = 0
                lastReportedCharOffset = 0
                lastReportedPage = jump
                _state.value = ReaderUiState(
                    loading = false,
                    work = detail.work,
                    detail = detail,
                    manifest = manifest,
                    neighbors = neighbors,
                    chapters = chapters,
                    offline = offline,
                    pageFiles = pageFiles,
                    downloaded = downloaded,
                    targetLanguage = targetLanguage,
                    jumpPage = jump,
                    jumpToEnd = requestedAtEnd,
                    canPrev = neighbors.prevWork != null,
                    canNext = neighbors.nextWork != null,
                    navigationTick = 1,
                )
            } else {
                val firstChapter = when {
                    requestedAtEnd -> chapters.lastOrNull()?.index ?: 0L
                    requestedChapter >= 0 -> requestedChapter.toLong()
                    pendingIsNewer && pending.chapterIdx != null -> pending.chapterIdx
                    serverProgress != null -> serverProgress.chapterIdx
                    else -> chapters.firstOrNull()?.index ?: 0L
                }.coerceAtLeast(0L)
                val anchorBlock = if (pendingIsNewer) pending.blockIdx else serverProgress?.blockIdx
                val anchorChar = if (pendingIsNewer) pending.charOffset else serverProgress?.charOffset
                val anchor = NovelAnchor(
                    blockIdx = (anchorBlock ?: 0L).toInt().coerceAtLeast(0),
                    charOffset = (anchorChar ?: 0L).toInt().coerceAtLeast(0),
                    pageIdx = (if (pendingIsNewer) pending.pageIdx else serverProgress?.pageIdx)?.toInt()?.coerceAtLeast(0) ?: 0,
                )
                lastReportedChapter = firstChapter
                lastReportedBlock = if (requestedAtEnd) -1 else anchor.blockIdx
                lastReportedCharOffset = if (requestedAtEnd) -1 else anchor.charOffset
                lastReportedPage = if (requestedAtEnd) -1 else anchor.pageIdx
                _state.value = ReaderUiState(
                    loading = false,
                    work = detail.work,
                    detail = detail,
                    manifest = manifest,
                    neighbors = neighbors,
                    chapters = chapters,
                    chapterIdx = firstChapter,
                    offline = offline,
                    downloaded = downloaded,
                    targetLanguage = targetLanguage,
                    jumpToEnd = requestedAtEnd || (chapters.lastOrNull()?.index == firstChapter && requestedAtEnd),
                    pendingAnchor = if (requestedAtEnd) null else anchor,
                    canPrev = firstChapter > 0L || neighbors.prevWork != null,
                    canNext = firstChapter < (chapters.lastOrNull()?.index ?: firstChapter) || neighbors.nextWork != null,
                    navigationTick = 1,
                )
                loadChapter(firstChapter, translated = false, jumpToEnd = requestedAtEnd, anchor = if (requestedAtEnd) null else anchor)
            }
        }
    }

    private fun loadChapter(
        chapterIdx: Long,
        translated: Boolean,
        jumpToEnd: Boolean = false,
        anchor: NovelAnchor? = null,
    ) {
        loadChapterJob?.cancel()
        _state.value = _state.value.copy(chapterIdx = chapterIdx, chapterLoading = true, chapterError = null, message = null)
        loadChapterJob = viewModelScope.launch {
            val current = _state.value
            val lang = if (translated) current.targetLanguage.takeIf { it.isNotBlank() } else null
            var content: ReadChapterContent? = null
            var fromOffline = current.offline
            try {
                content = api.chapterContent(workId, chapterIdx, lang = lang, original = null)
                if (!translated) {
                    try {
                        offlineStore.saveChapter(workId, chapterIdx, content, translated = false)
                    } catch (ce: CancellationException) {
                        throw ce
                    } catch (_: Throwable) {
                        // Best-effort offline cache write.
                    }
                }
            } catch (ce: CancellationException) {
                throw ce
            } catch (e: ApiException) {
                if (e.isNotFound) {
                    if (!isActive) return@launch
                    _state.value = _state.value.copy(chapterLoading = false, chapterError = "Chapter not found.")
                    return@launch
                }
                fromOffline = true
                content = offlineStore.cachedChapter(workId, chapterIdx, lang = lang)
            }
            if (!isActive) return@launch
            if (content == null) {
                _state.value = _state.value.copy(
                    chapterLoading = false,
                    chapterError = "Can't load this chapter while offline. Download the work from its detail screen first, or reconnect.",
                )
                return@launch
            }
            val blocks = ChapterHtmlParser.parse(content.html, content.resourcesBase)
            if (!isActive) return@launch
            val latest = _state.value
            val chapters = latest.chapters
            val maxIdx = chapters.lastOrNull()?.index ?: chapterIdx
            val neighbors = latest.neighbors
            val translationAvailable = content.translated ||
                chapters.firstOrNull { it.index == chapterIdx }?.hasTranslation == true
            _state.value = latest.copy(
                chapterIdx = chapterIdx,
                chapterContent = content,
                blocks = blocks,
                chapterLoading = false,
                chapterError = null,
                offline = fromOffline,
                showTranslated = translated && content.translated,
                translationAvailable = translationAvailable && latest.targetLanguage.isNotBlank(),
                navigationTick = latest.navigationTick + 1,
                jumpToEnd = jumpToEnd,
                pendingAnchor = if (jumpToEnd) null else anchor,
                jumpPage = null,
                canPrev = chapterIdx > 0L || neighbors.prevWork != null,
                canNext = chapterIdx < maxIdx || neighbors.nextWork != null,
            )
        }
    }

    /** Previous edge pull: previous chapter, or land at the END of the previous work. */
    fun onPrevEdge() {
        val s = _state.value
        if (s.chapterLoading) return
        flushProgress()
        if (!s.isFixedPage && s.chapterIdx > 0L) {
            val prevIdx = s.chapters.filter { it.index < s.chapterIdx }.maxOfOrNull { it.index } ?: (s.chapterIdx - 1)
            loadChapter(prevIdx, translated = false, jumpToEnd = true)
            return
        }
        val prevWork = s.neighbors.prevWork
        if (prevWork != null) {
            _state.value = s.copy(navigateTarget = NeighborTarget(prevWork.id, atEnd = true))
        }
    }

    /** Next edge pull: next chapter, or land at the START of the next work. */
    fun onNextEdge() {
        val s = _state.value
        if (s.chapterLoading) return
        flushProgress()
        val nextIdx = s.chapters.filter { it.index > s.chapterIdx }.minOfOrNull { it.index }
        if (!s.isFixedPage && nextIdx != null) {
            loadChapter(nextIdx, translated = false, jumpToEnd = false)
            return
        }
        val nextWork = s.neighbors.nextWork
        if (nextWork != null) {
            _state.value = s.copy(navigateTarget = NeighborTarget(nextWork.id, atEnd = false))
        }
    }

    fun consumeNavigateTarget() {
        _state.value = _state.value.copy(navigateTarget = null)
    }

    fun openChapter(chapterIdx: Long, jumpToEnd: Boolean = false, anchor: NovelAnchor? = null) {
        flushProgress()
        loadChapter(chapterIdx, translated = false, jumpToEnd = jumpToEnd, anchor = anchor)
    }

    fun toggleTranslation() {
        val s = _state.value
        if (s.chapterLoading || s.targetLanguage.isBlank()) return
        if (s.showTranslated) {
            loadChapter(s.chapterIdx, translated = false, jumpToEnd = false, anchor = _state.value.pendingAnchor)
        } else {
            loadChapter(s.chapterIdx, translated = true, jumpToEnd = false, anchor = _state.value.pendingAnchor)
        }
    }

    fun retryChapter() {
        loadChapter(_state.value.chapterIdx, translated = _state.value.showTranslated)
    }

    // ---- Progress reporting (3-page TRACK_POOL batching + force-jump) -------

    /** Fixed-page readers call this on every settled page. */
    fun reportFixedPage(pageIndex: Int) {
        val s = _state.value
        val pageCount = s.manifest?.pageCount?.takeIf { it > 0 } ?: return
        if (suppressNextAnchorReport) {
            suppressNextAnchorReport = false
            return
        }
        if (pageIndex == lastReportedPage && lastReportedChapter == 0L) return
        lastReportedPage = pageIndex
        lastReportedChapter = 0L
        lastReportedBlock = 0
        lastReportedCharOffset = 0
        val pct = ((pageIndex + 1).toDouble() / pageCount.toDouble()).coerceIn(0.0, 1.0)
        recordReadUpdate(
            ReadProgressUpdate(
                chapterIdx = 0L,
                blockIdx = 0L,
                charOffset = 0L,
                pct = pct,
                pageIdx = pageIndex.toLong(),
                clientUpdatedAt = System.currentTimeMillis(),
            ),
            scrollMode = false,
        )
    }

    /** Paged novel readers call this on page settle; anchors come from the paginator. */
    fun reportNovelPage(pageIndex: Int, pages: List<NovelPage>) {
        val s = _state.value
        if (pages.isEmpty()) return
        val anchor = NovelPaginator.anchorForPage(pages, pageIndex)
        val totalChapters = s.chapters.size.coerceAtLeast(1)
        val chapterFraction = NovelPaginator.progressForPage(pages, pageIndex).toDouble()
        val pct = ((s.chapterIdx.toDouble() + chapterFraction) / totalChapters.toDouble()).coerceIn(0.0, 1.0)
        reportAnchor(anchor, pageIndex, pct, scrollMode = false)
    }

    /** Continuous-scroll novel readers report the current block index. */
    fun reportNovelScroll(blockIdx: Int, pageCount: Int) {
        val s = _state.value
        val totalChapters = s.chapters.size.coerceAtLeast(1)
        val blockFraction = if (s.blocks.isEmpty()) 0.0 else (blockIdx.toDouble() / s.blocks.size.toDouble()).coerceIn(0.0, 1.0)
        val pct = ((s.chapterIdx.toDouble() + blockFraction) / totalChapters.toDouble()).coerceIn(0.0, 1.0)
        reportAnchor(NovelAnchor(blockIdx = blockIdx, charOffset = 0, pageIdx = 0), 0, pct, scrollMode = true)
    }

    private fun reportAnchor(anchor: NovelAnchor, pageIdx: Int, pct: Double, scrollMode: Boolean) {
        val s = _state.value
        if (suppressNextAnchorReport) {
            suppressNextAnchorReport = false
            return
        }
        if (
            s.chapterIdx == lastReportedChapter &&
            anchor.blockIdx == lastReportedBlock &&
            anchor.charOffset == lastReportedCharOffset &&
            pageIdx == lastReportedPage
        ) {
            return
        }
        lastReportedChapter = s.chapterIdx
        lastReportedBlock = anchor.blockIdx
        lastReportedCharOffset = anchor.charOffset
        lastReportedPage = pageIdx
        recordReadUpdate(
            ReadProgressUpdate(
                chapterIdx = s.chapterIdx,
                blockIdx = anchor.blockIdx.toLong(),
                charOffset = anchor.charOffset.toLong(),
                pct = pct,
                pageIdx = pageIdx.toLong(),
                clientUpdatedAt = System.currentTimeMillis(),
            ),
            scrollMode = scrollMode,
        )
    }

    private fun recordReadUpdate(update: ReadProgressUpdate, scrollMode: Boolean) {
        val now = update.clientUpdatedAt ?: System.currentTimeMillis()
        pendingReadUpdate = update
        readTurnsSinceFlush += 1
        if (ProgressBatchPolicy.shouldFlushRead(
                turnsSinceFlush = readTurnsSinceFlush,
                nowMs = now,
                lastFlushAtMs = lastReadFlushAtMs,
                scrollMode = scrollMode,
                force = false,
            )
        ) {
            flushProgress()
        }
    }

    /** Flush any buffered Read progress on a non-cancelled app scope. */
    fun flushProgress() {
        val update = pendingReadUpdate ?: return
        pendingReadUpdate = null
        readTurnsSinceFlush = 0
        lastReadFlushAtMs = System.currentTimeMillis()
        sync.submitReadProgressAsync(workId, update)
    }

    /** Server won conflict resolution: force-jump the active reader without echoing back. */
    private fun applyServerOverwrite(progress: ReadProgressDto) {
        val s = _state.value
        if (s.loading || s.work == null) return
        pendingReadUpdate = null
        readTurnsSinceFlush = 0
        lastReadFlushAtMs = System.currentTimeMillis()
        suppressNextAnchorReport = true
        if (s.isFixedPage) {
            val pageCount = s.manifest?.pageCount?.coerceAtLeast(1L) ?: 1L
            val targetPage = progress.pageIdx.toInt().coerceIn(0, (pageCount - 1L).toInt())
            lastReportedChapter = 0L
            lastReportedBlock = 0
            lastReportedCharOffset = 0
            lastReportedPage = targetPage
            _state.value = s.copy(
                work = s.work.copy(progress = progress, progressPct = progress.pct * 100.0),
                jumpPage = targetPage,
                jumpToEnd = false,
                navigationTick = s.navigationTick + 1,
            )
        } else {
            val targetChapter = progress.chapterIdx.coerceAtLeast(0L)
            val anchor = NovelAnchor(
                blockIdx = progress.blockIdx.toInt().coerceAtLeast(0),
                charOffset = progress.charOffset.toInt().coerceAtLeast(0),
                pageIdx = progress.pageIdx.toInt().coerceAtLeast(0),
            )
            lastReportedChapter = targetChapter
            lastReportedBlock = anchor.blockIdx
            lastReportedCharOffset = anchor.charOffset
            lastReportedPage = anchor.pageIdx
            if (targetChapter == s.chapterIdx) {
                _state.value = s.copy(
                    work = s.work.copy(progress = progress, progressPct = progress.pct * 100.0),
                    pendingAnchor = anchor,
                    jumpToEnd = false,
                    navigationTick = s.navigationTick + 1,
                )
            } else {
                _state.value = s.copy(
                    work = s.work.copy(progress = progress, progressPct = progress.pct * 100.0),
                )
                loadChapter(targetChapter, translated = s.showTranslated, jumpToEnd = false, anchor = anchor)
            }
        }
    }

    override fun onCleared() {
        flushProgress()
        super.onCleared()
    }

    // ---- Bookmarks (novel) --------------------------------------------------

    fun addBookmark(anchor: NovelAnchor, pageIdx: Int, pages: List<NovelPage>, label: String = "") {
        val s = _state.value
        val totalChapters = s.chapters.size.coerceAtLeast(1)
        val pct = ((s.chapterIdx.toDouble() + NovelPaginator.progressForPage(pages, pageIdx).toDouble()) / totalChapters.toDouble()).coerceIn(0.0, 1.0)
        viewModelScope.launch {
            try {
                val created = api.createBookmark(
                    workId,
                    CreateBookmarkRequest(
                        chapterIdx = s.chapterIdx,
                        blockIdx = anchor.blockIdx.toLong(),
                        charOffset = anchor.charOffset.toLong(),
                        pct = pct,
                        label = label.ifBlank { "Ch. ${s.chapterIdx + 1} · ${(pct * 100).toInt()}%" },
                    ),
                )
                _state.value = _state.value.copy(bookmarks = (s.bookmarks.filterNot { it.id == created.id } + created).sortedBy { it.chapterIdx }, message = "Bookmark added.")
            } catch (e: ApiException) {
                _state.value = _state.value.copy(message = if (e.isNetwork) "Bookmarks need a connection — saved progress will sync later." else e.userMessage())
            }
        }
    }

    fun deleteBookmark(id: Long) {
        viewModelScope.launch {
            try {
                api.deleteBookmark(id)
                _state.value = _state.value.copy(bookmarks = _state.value.bookmarks.filterNot { it.id == id })
            } catch (e: ApiException) {
                _state.value = _state.value.copy(message = e.userMessage())
            }
        }
    }

    fun jumpToBookmark(bookmark: BookmarkDto) {
        val anchor = NovelAnchor(bookmark.blockIdx.toInt().coerceAtLeast(0), bookmark.charOffset.toInt().coerceAtLeast(0), 0)
        val s = _state.value
        if (bookmark.chapterIdx == s.chapterIdx && !s.isFixedPage) {
            _state.value = s.copy(
                pendingAnchor = anchor,
                jumpToEnd = false,
                navigationTick = s.navigationTick + 1,
                message = null,
            )
        } else {
            loadChapter(bookmark.chapterIdx, translated = false, jumpToEnd = false, anchor = anchor)
        }
    }

    fun clearMessage() {
        _state.value = _state.value.copy(message = null)
    }
}
