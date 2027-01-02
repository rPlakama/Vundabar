package dev.vundabar.mobile.feature.read

import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.vundabar.mobile.core.network.ApiException
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.CollectionDto
import dev.vundabar.mobile.core.network.dto.CollectionItemsRequest
import dev.vundabar.mobile.core.network.dto.CreateCollectionRequest
import dev.vundabar.mobile.core.network.dto.CreateTranslationJobRequest
import dev.vundabar.mobile.core.network.dto.LikeRequest
import dev.vundabar.mobile.core.network.dto.MediaSpace
import dev.vundabar.mobile.core.network.dto.ReadProgressUpdate
import dev.vundabar.mobile.core.network.dto.ReadSeriesDetail
import dev.vundabar.mobile.core.network.dto.ReadWorkCard
import dev.vundabar.mobile.core.network.dto.ReadWorkDetail
import dev.vundabar.mobile.core.network.dto.ReaderKind
import dev.vundabar.mobile.core.downloads.DownloadCoordinator
import dev.vundabar.mobile.core.downloads.DownloadQueuePolicy
import dev.vundabar.mobile.core.downloads.DownloadStatus
import dev.vundabar.mobile.core.sync.OfflineStore
import javax.inject.Inject
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

data class ReadDetailUiState(
    val loading: Boolean = true,
    val detail: ReadWorkDetail? = null,
    val error: String? = null,
    val liked: Boolean = false,
    val busy: Boolean = false,
    val collections: List<CollectionDto> = emptyList(),
    val loadingCollections: Boolean = false,
    val isDownloaded: Boolean = false,
    val downloading: Boolean = false,
    val downloadProgress: Float = 0f,
    val message: String? = null,
    val actionError: String? = null,
    val translationStarted: Boolean = false,
)

/**
 * Read work detail: Resume/Read, Like, Translate (creates a translation job
 * using the account's translation prefs), Download for offline, add to
 * collection, chapter list, series link and neighbors (prev/next volume).
 */
@HiltViewModel
class ReadDetailViewModel @Inject constructor(
    savedStateHandle: SavedStateHandle,
    private val api: VundabarApi,
    private val offlineStore: OfflineStore,
    private val downloadCoordinator: DownloadCoordinator,
) : ViewModel() {
    val workId: Long = savedStateHandle.get<Long>("workId") ?: 0L

    private val _state = MutableStateFlow(ReadDetailUiState())
    val state: StateFlow<ReadDetailUiState> = _state.asStateFlow()
    private var downloadObserverJob: kotlinx.coroutines.Job? = null

    init {
        load()
    }

    fun load() {
        _state.update { it.copy(loading = true, error = null) }
        viewModelScope.launch {
            try {
                val detail = api.readWork(workId)
                val downloaded = runCatching { offlineStore.isDownloaded(workId) }.getOrDefault(false)
                _state.update {
                    it.copy(
                        loading = false,
                        detail = detail,
                        error = null,
                        liked = detail.work.liked,
                        isDownloaded = downloaded,
                    )
                }
            } catch (e: ApiException) {
                _state.update { it.copy(loading = false, error = e.userMessage()) }
            }
        }
    }

    fun clearMessage() = _state.update { it.copy(message = null, actionError = null) }
    fun consumeTranslationStarted() = _state.update { it.copy(translationStarted = false) }

    fun markRead() {
        val current = _state.value
        val detail = current.detail ?: return
        if (current.busy) return
        val work = detail.work
        val fixed = work.readerKind == ReaderKind.FixedPage
        val payload = ReadProgressUpdate(
            chapterIdx = if (fixed) 0L else (work.chapterCount - 1L).coerceAtLeast(0L),
            pageIdx = if (fixed) (work.pageCount - 1L).coerceAtLeast(0L) else 0L,
            blockIdx = 0L,
            charOffset = 0L,
            pct = 1.0,
        )
        _state.update { it.copy(busy = true, actionError = null, message = null) }
        viewModelScope.launch {
            try {
                val dto = api.readProgress(workId, payload)
                _state.update { state ->
                    state.copy(
                        busy = false,
                        detail = state.detail?.let { d ->
                            d.copy(work = d.work.copy(progress = dto, progressPct = 100.0))
                        },
                        message = "Marked as read.",
                    )
                }
            } catch (e: ApiException) {
                _state.update { it.copy(busy = false, actionError = e.userMessage()) }
            }
        }
    }

    fun markUnread() {
        val current = _state.value
        if (current.busy || current.detail == null) return
        _state.update { it.copy(busy = true, actionError = null, message = null) }
        viewModelScope.launch {
            try {
                api.clearReadProgress(workId)
                _state.update { state ->
                    state.copy(
                        busy = false,
                        detail = state.detail?.let { d ->
                            d.copy(work = d.work.copy(progress = null, progressPct = 0.0))
                        },
                        message = "Reading progress cleared.",
                    )
                }
            } catch (e: ApiException) {
                _state.update { it.copy(busy = false, actionError = e.userMessage()) }
            }
        }
    }

    fun markReadUpTo(chapterIdx: Int) {
        val current = _state.value
        val detail = current.detail ?: return
        if (current.busy) return
        val total = detail.chapters.size.coerceAtLeast(detail.work.chapterCount.toInt()).coerceAtLeast(1)
        val idx = chapterIdx.coerceIn(0, total - 1)
        if (idx >= total - 1) {
            markRead()
            return
        }
        val nextIdx = (idx + 1).toLong()
        val pct = (nextIdx.toDouble() / total.toDouble()).coerceIn(0.0, 0.99)
        _state.update { it.copy(busy = true, actionError = null, message = null) }
        viewModelScope.launch {
            try {
                val dto = api.readProgress(
                    workId,
                    ReadProgressUpdate(chapterIdx = nextIdx, blockIdx = 0L, charOffset = 0L, pageIdx = 0L, pct = pct),
                )
                _state.update { state ->
                    state.copy(
                        busy = false,
                        detail = state.detail?.let { d ->
                            d.copy(work = d.work.copy(progress = dto, progressPct = pct * 100.0))
                        },
                        message = "Marked read up to chapter ${idx + 1}.",
                    )
                }
            } catch (e: ApiException) {
                _state.update { it.copy(busy = false, actionError = e.userMessage()) }
            }
        }
    }

    fun toggleLike() {
        val current = _state.value
        if (current.busy || current.detail == null) return
        val next = !current.liked
        _state.update { it.copy(liked = next, busy = true, actionError = null) }
        viewModelScope.launch {
            try {
                api.readLike(workId, LikeRequest(next))
                _state.update { it.copy(busy = false, message = if (next) "Added to likes." else "Removed from likes.") }
            } catch (e: ApiException) {
                _state.update { it.copy(busy = false, liked = !next, actionError = e.userMessage()) }
            }
        }
    }

    /** Create a translation job for the current chapter (or the whole work when unstarted). */
    fun translate() {
        val current = _state.value
        if (current.busy || current.detail == null) return
        _state.update { it.copy(busy = true, actionError = null, message = null) }
        viewModelScope.launch {
            try {
                val prefs = api.translationPrefs()
                val chapterIdx = current.detail.work.progress?.chapterIdx
                val job = api.createTranslationJob(
                    CreateTranslationJobRequest(
                        workId = workId,
                        chapterIdx = chapterIdx,
                        sourceLanguage = prefs.sourceLanguage,
                        targetLanguage = prefs.targetLanguage,
                        provider = prefs.provider,
                    ),
                )
                _state.update {
                    it.copy(
                        busy = false,
                        translationStarted = true,
                        message = "Translation job queued for ${job.targetLanguage} (${job.provider.label}).",
                    )
                }
            } catch (e: ApiException) {
                _state.update { it.copy(busy = false, actionError = e.userMessage()) }
            }
        }
    }

    /** Queue the work in the unified Download Manager for offline reading. */
    fun download() {
        val current = _state.value
        val detail = current.detail ?: return
        if (current.downloading) return
        downloadCoordinator.enqueueRead(
            workId = workId,
            title = detail.work.title,
            readerKind = detail.work.readerKind.wire,
        )
        _state.update {
            it.copy(
                downloading = true,
                downloadProgress = 0f,
                actionError = null,
                message = "Queued “${detail.work.title}” in Download Manager.",
            )
        }
        downloadObserverJob?.cancel()
        downloadObserverJob = viewModelScope.launch {
            val taskId = DownloadQueuePolicy.taskIdForRead(workId)
            downloadCoordinator.tasks.collect { list ->
                val task = list.firstOrNull { it.id == taskId } ?: return@collect
                when (task.status) {
                    DownloadStatus.Downloading -> _state.update {
                        it.copy(downloading = true, downloadProgress = task.progressFraction)
                    }
                    DownloadStatus.Completed -> {
                        _state.update {
                            it.copy(
                                downloading = false,
                                isDownloaded = true,
                                downloadProgress = 1f,
                                message = "Downloaded “${it.workTitle()}” for offline reading.",
                            )
                        }
                    }
                    DownloadStatus.Failed -> {
                        _state.update {
                            it.copy(
                                downloading = false,
                                actionError = task.errorMessage ?: "Download failed.",
                            )
                        }
                    }
                    else -> Unit
                }
            }
        }
    }

    fun loadCollections() {
        if (_state.value.loadingCollections) return
        _state.update { it.copy(loadingCollections = true) }
        viewModelScope.launch {
            runCatching { api.collections(MediaSpace.Read.wire) }
                .onSuccess { list -> _state.update { it.copy(collections = list, loadingCollections = false) } }
                .onFailure { _state.update { it.copy(loadingCollections = false) } }
        }
    }

    fun addToCollection(collectionId: Long) {
        viewModelScope.launch {
            try {
                api.addCollectionItem(collectionId, CollectionItemsRequest(MediaSpace.Read, workId))
                _state.update { it.copy(message = "Added to collection.") }
            } catch (e: ApiException) {
                _state.update { it.copy(actionError = e.userMessage()) }
            }
        }
    }

    fun createCollectionAndAdd(name: String) {
        val trimmed = name.trim()
        if (trimmed.isEmpty()) {
            _state.update { it.copy(actionError = "Enter a collection name.") }
            return
        }
        viewModelScope.launch {
            try {
                val created = api.createCollection(CreateCollectionRequest(MediaSpace.Read, trimmed))
                api.addCollectionItem(created.id, CollectionItemsRequest(MediaSpace.Read, workId))
                _state.update {
                    it.copy(
                        collections = it.collections + created,
                        message = "Created “${created.name}” and added this work.",
                    )
                }
            } catch (e: ApiException) {
                _state.update { it.copy(actionError = e.userMessage()) }
            }
        }
    }

    private fun ReadDetailUiState.workTitle(): String = detail?.work?.title ?: "this work"
}

data class ReadSeriesUiState(
    val loading: Boolean = true,
    val detail: ReadSeriesDetail? = null,
    val error: String? = null,
    val busy: Boolean = false,
    val message: String? = null,
    val selectedIds: Set<Long> = emptySet(),
)

/** Read series detail (manga/novel series volumes with resume + mark-read bulk ops). */
@HiltViewModel
class ReadSeriesViewModel @Inject constructor(
    savedStateHandle: SavedStateHandle,
    private val api: VundabarApi,
) : ViewModel() {
    val seriesId: Long = savedStateHandle.get<Long>("seriesId") ?: 0L

    private val _state = MutableStateFlow(ReadSeriesUiState())
    val state: StateFlow<ReadSeriesUiState> = _state.asStateFlow()

    init {
        load()
    }

    fun load() {
        _state.update { it.copy(loading = true, error = null) }
        viewModelScope.launch {
            try {
                _state.update { it.copy(loading = false, detail = api.readSeries(seriesId), error = null) }
            } catch (e: ApiException) {
                _state.update { it.copy(loading = false, error = e.userMessage()) }
            }
        }
    }

    fun toggleSelect(workId: Long) {
        _state.update { s ->
            val next = if (workId in s.selectedIds) s.selectedIds - workId else s.selectedIds + workId
            s.copy(selectedIds = next)
        }
    }

    fun toggleSelectAll() {
        val works = _state.value.detail?.works.orEmpty()
        if (works.isEmpty()) return
        val allIds = works.map { it.id }.toSet()
        _state.update { s ->
            s.copy(selectedIds = if (s.selectedIds.containsAll(allIds)) emptySet() else allIds)
        }
    }

    fun markSelected(markRead: Boolean) {
        val works = _state.value.detail?.works.orEmpty()
        val chosen = works.filter { it.id in _state.value.selectedIds }
        if (chosen.isNotEmpty()) markWorks(chosen, markRead)
    }

    fun markWork(work: ReadWorkCard, markRead: Boolean) = markWorks(listOf(work), markRead)

    fun markAll(markRead: Boolean) {
        val works = _state.value.detail?.works.orEmpty()
        if (works.isNotEmpty()) markWorks(works, markRead)
    }

    fun markReadUpTo(targetWork: ReadWorkCard) {
        val works = _state.value.detail?.works.orEmpty()
        val idx = works.indexOfFirst { it.id == targetWork.id }
        if (idx >= 0) markWorks(works.take(idx + 1), markRead = true)
    }

    private fun markWorks(works: List<ReadWorkCard>, markRead: Boolean) {
        if (works.isEmpty() || _state.value.busy) return
        _state.update { it.copy(busy = true, error = null, message = null) }
        viewModelScope.launch {
            var ok = 0
            var fail = 0
            for (work in works) {
                val res = runCatching {
                    if (markRead) {
                        val fixed = work.readerKind == ReaderKind.FixedPage
                        api.readProgress(
                            work.id,
                            ReadProgressUpdate(
                                chapterIdx = if (fixed) 0L else (work.chapterCount - 1L).coerceAtLeast(0L),
                                pageIdx = if (fixed) (work.pageCount - 1L).coerceAtLeast(0L) else 0L,
                                blockIdx = 0L,
                                charOffset = 0L,
                                pct = 1.0,
                            ),
                        )
                    } else {
                        api.clearReadProgress(work.id)
                    }
                }
                if (res.isSuccess) ok += 1 else fail += 1
            }
            val refreshed = runCatching { api.readSeries(seriesId) }.getOrNull()
            _state.update { s ->
                s.copy(
                    busy = false,
                    detail = refreshed ?: s.detail,
                    selectedIds = emptySet(),
                    message = when {
                        ok > 0 && fail == 0 -> if (markRead) "Marked $ok work${if (ok == 1) "" else "s"} as read." else "Reset progress for $ok work${if (ok == 1) "" else "s"}."
                        ok > 0 -> "Updated $ok of ${works.size} works ($fail failed)."
                        else -> null
                    },
                    error = if (ok == 0) "Could not update reading progress." else null,
                )
            }
        }
    }
}
