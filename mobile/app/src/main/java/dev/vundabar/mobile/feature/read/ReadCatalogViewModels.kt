package dev.vundabar.mobile.feature.read

import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.vundabar.mobile.core.network.ApiException
import dev.vundabar.mobile.core.network.ConnectivityMonitor
import dev.vundabar.mobile.core.network.PagedUiState
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.CollectionDetailDto
import dev.vundabar.mobile.core.network.dto.CollectionDto
import dev.vundabar.mobile.core.network.dto.CollectionItemsRequest
import dev.vundabar.mobile.core.network.dto.CreateCollectionRequest
import dev.vundabar.mobile.core.network.dto.LibraryDto
import dev.vundabar.mobile.core.network.dto.MediaSpace
import dev.vundabar.mobile.core.network.dto.ReadFacetsDto
import dev.vundabar.mobile.core.network.dto.ReadHomeDto
import dev.vundabar.mobile.core.network.dto.ReadSeriesSummary
import dev.vundabar.mobile.core.network.dto.ReadWorkCard
import dev.vundabar.mobile.core.network.dto.ReadWorksPage
import dev.vundabar.mobile.core.network.dto.ReadWorksQuery
import dev.vundabar.mobile.core.network.dto.SseEvent
import javax.inject.Inject
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

data class ReadHomeUiState(
    val loading: Boolean = true,
    val home: ReadHomeDto? = null,
    val error: String? = null,
)

/** Isolated Read Home shelves: library tiles, Continue Reading, Recently Added. */
@HiltViewModel
class ReadHomeViewModel @Inject constructor(
    private val api: VundabarApi,
    private val connectivity: ConnectivityMonitor,
) : ViewModel() {
    private val _state = MutableStateFlow(ReadHomeUiState())
    val state: StateFlow<ReadHomeUiState> = _state.asStateFlow()
    private var loadJob: Job? = null
    private var lastFetchAtMs: Long = 0L

    init {
        load(silent = false)
        viewModelScope.launch {
            connectivity.events.collect { event ->
                if (event is SseEvent.LibraryUpdated && event.space == MediaSpace.Read) {
                    load(silent = true)
                }
            }
        }
        viewModelScope.launch {
            var wasOnline = connectivity.online.value
            connectivity.online.collect { isOnline ->
                if (isOnline && !wasOnline) {
                    load(silent = true)
                }
                wasOnline = isOnline
            }
        }
    }

    fun refreshOnResume() {
        val now = android.os.SystemClock.elapsedRealtime()
        if (now - lastFetchAtMs >= HOME_RESUME_REFRESH_MS) {
            load(silent = _state.value.home != null)
        }
    }

    fun load(silent: Boolean = false) {
        if (silent && loadJob?.isActive == true) return
        loadJob?.cancel()
        lastFetchAtMs = android.os.SystemClock.elapsedRealtime()
        if (!silent || _state.value.home == null) {
            _state.value = _state.value.copy(loading = true, error = null)
        }
        loadJob = viewModelScope.launch {
            try {
                _state.value = ReadHomeUiState(loading = false, home = api.readHome(), error = null)
            } catch (e: CancellationException) {
                throw e
            } catch (e: ApiException) {
                if (!silent || _state.value.home == null) {
                    _state.value = _state.value.copy(loading = false, error = e.userMessage())
                }
            }
        }
    }

    private companion object {
        const val HOME_RESUME_REFRESH_MS = 1_500L
    }
}

data class ReadLibrariesUiState(
    val loading: Boolean = true,
    val libraries: List<LibraryDto> = emptyList(),
    val error: String? = null,
)

@HiltViewModel
class ReadLibrariesViewModel @Inject constructor(
    private val api: VundabarApi,
) : ViewModel() {
    private val _state = MutableStateFlow(ReadLibrariesUiState())
    val state: StateFlow<ReadLibrariesUiState> = _state.asStateFlow()

    init {
        load()
    }

    fun load() {
        _state.value = _state.value.copy(loading = true, error = null)
        viewModelScope.launch {
            try {
                _state.value = ReadLibrariesUiState(loading = false, libraries = api.readLibraries(), error = null)
            } catch (e: ApiException) {
                _state.value = _state.value.copy(loading = false, error = e.userMessage())
            }
        }
    }
}

enum class ReadLibraryTab(val label: String) {
    Works("Works"),
    Series("Series"),
    Filters("Tags & Filters"),
    Unread("Unread"),
}

data class ReadLibraryUiState(
    val library: LibraryDto? = null,
    val tab: ReadLibraryTab = ReadLibraryTab.Works,
    val facets: ReadFacetsDto = ReadFacetsDto(),
    val sort: String = "title",
    val order: String = "asc",
    val unread: Boolean = false,
    val tag: String? = null,
    val author: String? = null,
    val kind: String? = null,
    val queryText: String = "",
    val page: PagedUiState<ReadWorkCard> = PagedUiState(),
    val series: List<ReadSeriesSummary> = emptyList(),
    val seriesLoading: Boolean = false,
    val seriesError: String? = null,
) {
    val hasActiveFilters: Boolean
        get() = tag != null || author != null || kind != null || queryText.isNotBlank()
}

/**
 * Read library works grid: facet chips (tags/authors/kinds), unread filter,
 * `@tag`/`!@tag` search text (forwarded as `q`), sort chips and keyset paging.
 */
@HiltViewModel
class ReadLibraryViewModel @Inject constructor(
    savedStateHandle: SavedStateHandle,
    private val api: VundabarApi,
) : ViewModel() {
    val libraryId: Long = savedStateHandle.get<Long>("libraryId") ?: 0L

    private val _state = MutableStateFlow(ReadLibraryUiState())
    val state: StateFlow<ReadLibraryUiState> = _state.asStateFlow()

    init {
        loadFacets()
        load(reset = true)
    }

    private fun loadFacets() {
        viewModelScope.launch {
            runCatching { api.readFacets(libraryId) }
                .onSuccess { facets -> _state.value = _state.value.copy(facets = facets) }
        }
    }

    fun reload() {
        loadFacets()
        if (_state.value.tab == ReadLibraryTab.Series) {
            loadSeries()
        } else {
            load(reset = true)
        }
    }

    fun selectTab(tab: ReadLibraryTab) {
        val current = _state.value
        if (current.tab == tab) return
        when (tab) {
            ReadLibraryTab.Works -> {
                val unreadChanged = current.unread
                _state.value = current.copy(tab = tab, unread = false)
                if (unreadChanged || current.page.items.isEmpty()) load(reset = true)
            }
            ReadLibraryTab.Unread -> {
                val unreadChanged = !current.unread
                _state.value = current.copy(tab = tab, unread = true)
                if (unreadChanged || current.page.items.isEmpty()) load(reset = true)
            }
            ReadLibraryTab.Series -> {
                _state.value = current.copy(tab = tab)
                loadSeries()
            }
            ReadLibraryTab.Filters -> {
                _state.value = current.copy(tab = tab)
            }
        }
    }

    fun loadSeries() {
        val s = _state.value
        _state.value = s.copy(seriesLoading = true, seriesError = null)
        viewModelScope.launch {
            try {
                val params = buildMap {
                    s.tag?.let { put("tag", it) }
                    s.queryText.trim().takeIf { it.isNotBlank() }?.let { put("q", it) }
                }
                val resp = api.readLibrarySeries(libraryId, params)
                _state.value = _state.value.copy(
                    library = resp.library ?: _state.value.library,
                    series = resp.series,
                    seriesLoading = false,
                    seriesError = null,
                )
            } catch (e: ApiException) {
                _state.value = _state.value.copy(seriesLoading = false, seriesError = e.userMessage())
            }
        }
    }

    fun loadMore() {
        if (_state.value.page.canLoadMore) load(reset = false)
    }

    fun onQueryChange(value: String) {
        _state.value = _state.value.copy(queryText = value)
    }

    fun submitQuery() {
        load(reset = true)
    }

    fun selectSort(sort: String) {
        if (sort == _state.value.sort) {
            toggleOrder()
            return
        }
        _state.value = _state.value.copy(sort = sort, order = if (sort == "added") "desc" else "asc")
        load(reset = true)
    }

    fun toggleOrder() {
        _state.value = _state.value.copy(order = if (_state.value.order == "asc") "desc" else "asc")
        load(reset = true)
    }

    fun toggleUnread() {
        _state.value = _state.value.copy(unread = !_state.value.unread)
        load(reset = true)
    }

    fun toggleTag(value: String?) {
        _state.value = _state.value.copy(tag = if (_state.value.tag == value) null else value)
        load(reset = true)
    }

    fun toggleAuthor(value: String?) {
        _state.value = _state.value.copy(author = if (_state.value.author == value) null else value)
        load(reset = true)
    }

    fun toggleKind(value: String?) {
        _state.value = _state.value.copy(kind = if (_state.value.kind == value) null else value)
        load(reset = true)
    }

    fun clearFilters() {
        val current = _state.value
        _state.value = current.copy(
            tag = null,
            author = null,
            kind = null,
            queryText = "",
        )
        if (current.tab == ReadLibraryTab.Series) {
            loadSeries()
        } else {
            load(reset = true)
        }
    }

    private fun load(reset: Boolean) {
        val s = _state.value
        val pageState = if (reset) {
            PagedUiState(loading = true, items = emptyList(), nextCursor = null, error = null, endReached = false)
        } else {
            s.page.copy(loadingMore = true, error = null)
        }
        _state.value = s.copy(page = pageState)
        viewModelScope.launch {
            try {
                val query = ReadWorksQuery(
                    sort = s.sort,
                    order = s.order,
                    unread = if (s.unread) true else null,
                    tag = s.tag,
                    author = s.author,
                    kind = s.kind,
                    q = s.queryText.trim().takeIf { it.isNotBlank() },
                    limit = PAGE_LIMIT,
                    cursor = if (reset) null else s.page.nextCursor,
                )
                val response: ReadWorksPage = api.readWorks(libraryId, query.toQueryMap())
                val cursor = response.nextCursor ?: response.page.nextCursor
                val current = _state.value
                val merged = if (reset) response.works else current.page.items + response.works
                _state.value = current.copy(
                    library = response.library ?: current.library,
                    page = PagedUiState(
                        loading = false,
                        loadingMore = false,
                        items = merged,
                        nextCursor = cursor,
                        error = null,
                        endReached = cursor == null,
                    ),
                )
            } catch (e: ApiException) {
                val current = _state.value
                _state.value = current.copy(
                    page = current.page.copy(loading = false, loadingMore = false, error = e.userMessage()),
                )
            }
        }
    }

    companion object {
        const val PAGE_LIMIT = 36
    }
}

enum class ReadListMode { LIKES, HISTORY, COLLECTIONS, COLLECTION }

data class ReadListsUiState(
    val loading: Boolean = true,
    val error: String? = null,
    val works: List<ReadWorkCard> = emptyList(),
    val collections: List<CollectionDto> = emptyList(),
    val collectionDetail: CollectionDetailDto? = null,
    val busy: Boolean = false,
    val message: String? = null,
    val actionError: String? = null,
)

/** Read Likes / History / Collections / Collection detail. */
@HiltViewModel
class ReadListsViewModel @Inject constructor(
    private val api: VundabarApi,
) : ViewModel() {
    private val _state = MutableStateFlow(ReadListsUiState())
    val state: StateFlow<ReadListsUiState> = _state.asStateFlow()

    fun load(mode: ReadListMode, collectionId: Long? = null) {
        _state.value = ReadListsUiState(loading = true)
        viewModelScope.launch {
            try {
                when (mode) {
                    ReadListMode.LIKES -> {
                        val list = api.readLikes()
                        _state.value = ReadListsUiState(loading = false, works = list.works)
                    }
                    ReadListMode.HISTORY -> {
                        val list = api.readHistory()
                        _state.value = ReadListsUiState(loading = false, works = list.works)
                    }
                    ReadListMode.COLLECTIONS -> {
                        val collections = api.collections(MediaSpace.Read.wire)
                        _state.value = ReadListsUiState(loading = false, collections = collections)
                    }
                    ReadListMode.COLLECTION -> {
                        if (collectionId == null) {
                            _state.value = ReadListsUiState(loading = false, error = "Collection not found.")
                        } else {
                            _state.value = ReadListsUiState(loading = false, collectionDetail = api.collection(collectionId))
                        }
                    }
                }
            } catch (e: ApiException) {
                _state.value = ReadListsUiState(loading = false, error = e.userMessage())
            }
        }
    }

    fun createCollection(name: String) {
        val trimmed = name.trim()
        if (trimmed.isEmpty()) return
        viewModelScope.launch {
            update { it.copy(busy = true, actionError = null, message = null) }
            try {
                val created = api.createCollection(CreateCollectionRequest(MediaSpace.Read, trimmed))
                val collections = api.collections(MediaSpace.Read.wire)
                update { it.copy(busy = false, collections = collections, message = "Created “${created.name}”.") }
            } catch (e: ApiException) {
                update { it.copy(busy = false, actionError = e.userMessage()) }
            }
        }
    }

    fun deleteCollection(id: Long) {
        viewModelScope.launch {
            update { it.copy(busy = true, actionError = null, message = null) }
            try {
                api.deleteCollection(id)
                val collections = api.collections(MediaSpace.Read.wire)
                update { it.copy(busy = false, collections = collections, message = "Collection deleted.") }
            } catch (e: ApiException) {
                update { it.copy(busy = false, actionError = e.userMessage()) }
            }
        }
    }

    fun removeFromCollection(collectionId: Long, entryId: Long) {
        viewModelScope.launch {
            try {
                api.removeCollectionItem(collectionId, entryId)
                val detail = api.collection(collectionId)
                update { it.copy(collectionDetail = detail) }
            } catch (e: ApiException) {
                update { it.copy(actionError = e.userMessage()) }
            }
        }
    }

    fun clearMessage() = update { it.copy(message = null, actionError = null) }

    private fun update(transform: (ReadListsUiState) -> ReadListsUiState) {
        _state.value = transform(_state.value)
    }
}
