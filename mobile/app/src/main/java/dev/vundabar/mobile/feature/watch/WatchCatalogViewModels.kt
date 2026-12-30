package dev.vundabar.mobile.feature.watch

import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.vundabar.mobile.core.network.ApiException
import dev.vundabar.mobile.core.network.ConnectivityMonitor
import dev.vundabar.mobile.core.network.PagedUiState
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.LibraryDto
import dev.vundabar.mobile.core.network.dto.LibraryKind
import dev.vundabar.mobile.core.network.dto.MediaSpace
import dev.vundabar.mobile.core.network.dto.SseEvent
import dev.vundabar.mobile.core.network.dto.WatchFacetsDto
import dev.vundabar.mobile.core.network.dto.WatchHomeDto
import dev.vundabar.mobile.core.network.dto.WatchItemCard
import dev.vundabar.mobile.core.network.dto.WatchItemsPage
import dev.vundabar.mobile.core.network.dto.WatchItemsQuery
import dev.vundabar.mobile.core.network.dto.WatchSeriesListItem
import dev.vundabar.mobile.core.network.dto.WatchSeriesPage
import javax.inject.Inject
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

data class WatchHomeUiState(
    val loading: Boolean = true,
    val home: WatchHomeDto? = null,
    val error: String? = null,
)

/** Isolated Watch Home shelves: library tiles, Continue Watching, Next Up, Recently Added. */
@HiltViewModel
class WatchHomeViewModel @Inject constructor(
    private val api: VundabarApi,
    private val connectivity: ConnectivityMonitor,
) : ViewModel() {
    private val _state = MutableStateFlow(WatchHomeUiState())
    val state: StateFlow<WatchHomeUiState> = _state.asStateFlow()
    private var loadJob: Job? = null
    private var lastFetchAtMs: Long = 0L

    init {
        load(silent = false)
        viewModelScope.launch {
            connectivity.events.collect { event ->
                if (event is SseEvent.LibraryUpdated && event.space == MediaSpace.Watch) {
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
                val home = api.watchHome()
                _state.value = WatchHomeUiState(loading = false, home = home, error = null)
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

data class WatchLibrariesUiState(
    val loading: Boolean = true,
    val libraries: List<LibraryDto> = emptyList(),
    val error: String? = null,
)

/** Watch library index (typed libraries for the Watch space, ACL-filtered by server). */
@HiltViewModel
class WatchLibrariesViewModel @Inject constructor(
    private val api: VundabarApi,
) : ViewModel() {
    private val _state = MutableStateFlow(WatchLibrariesUiState())
    val state: StateFlow<WatchLibrariesUiState> = _state.asStateFlow()

    init {
        load()
    }

    fun load() {
        _state.value = _state.value.copy(loading = true, error = null)
        viewModelScope.launch {
            try {
                _state.value = WatchLibrariesUiState(loading = false, libraries = api.watchLibraries(), error = null)
            } catch (e: ApiException) {
                _state.value = _state.value.copy(loading = false, error = e.userMessage())
            }
        }
    }
}

enum class WatchLibraryTab(val label: String) {
    Series("Series"),
    Filters("Genres & Filters"),
    Unwatched("Unwatched"),
    Items("Items"),
}

enum class WatchFilterKey(val label: String) {
    Genre("Genre"),
    Year("Year"),
    Studio("Studio"),
    Person("Person"),
    Tag("Tag"),
}

data class WatchActiveFilter(
    val key: WatchFilterKey,
    val label: String,
    val value: String,
)

data class WatchSortOption(
    val key: String,
    val order: String,
    val label: String,
)

internal val WATCH_SORT_OPTIONS: List<WatchSortOption> = listOf(
    WatchSortOption("title", "asc", "Title (A–Z)"),
    WatchSortOption("title", "desc", "Title (Z–A)"),
    WatchSortOption("year", "desc", "Year (Newest first)"),
    WatchSortOption("year", "asc", "Year (Oldest first)"),
    WatchSortOption("added", "desc", "Added (Newest first)"),
    WatchSortOption("added", "asc", "Added (Oldest first)"),
    WatchSortOption("duration", "desc", "Duration (Longest first)"),
    WatchSortOption("duration", "asc", "Duration (Shortest first)"),
    WatchSortOption("rating", "desc", "Rating (Highest first)"),
    WatchSortOption("rating", "asc", "Rating (Lowest first)"),
)

internal fun currentWatchSortOption(sort: String, order: String): WatchSortOption =
    WATCH_SORT_OPTIONS.firstOrNull { it.key == sort && it.order == order } ?: WATCH_SORT_OPTIONS.first()

/** Series and Anime libraries default to the Series tab first, matching the Web shell. */
fun isSeriesWatchLibrary(library: LibraryDto?): Boolean =
    library?.kind == LibraryKind.Series || library?.kind == LibraryKind.Anime

fun watchLibraryTabsFor(library: LibraryDto?): List<WatchLibraryTab> =
    if (isSeriesWatchLibrary(library)) {
        listOf(WatchLibraryTab.Series, WatchLibraryTab.Filters, WatchLibraryTab.Unwatched, WatchLibraryTab.Items)
    } else {
        listOf(WatchLibraryTab.Items, WatchLibraryTab.Series, WatchLibraryTab.Filters, WatchLibraryTab.Unwatched)
    }

fun defaultWatchLibraryTab(library: LibraryDto?): WatchLibraryTab =
    if (isSeriesWatchLibrary(library)) WatchLibraryTab.Series else WatchLibraryTab.Items

/** Server `/watch/libraries/{id}/series` rejects `duration`; fall back to `title`. */
fun watchSeriesSortFor(sort: String): String =
    if (sort == "duration") "title" else sort

fun watchLibrarySubtitle(library: LibraryDto?, totalCount: Long?): String? {
    val lib = library ?: return null
    val count = totalCount ?: lib.entryCount
    return if (count != null) {
        "${lib.kind.label} · $count ${if (count == 1L) "title" else "titles"}"
    } else {
        lib.kind.label
    }
}

fun watchItemsCountText(state: WatchLibraryUiState): String {
    if (state.page.loading) return "Loading titles…"
    val total = state.itemsTotal ?: state.page.items.size.toLong()
    val label = "$total ${if (total == 1L) "title" else "titles"}"
    val active = state.activeFilterCount
    return when {
        active > 0 -> "$label · $active filter${if (active == 1) "" else "s"} active"
        state.tab == WatchLibraryTab.Unwatched -> "$label unwatched"
        else -> label
    }
}

internal fun WatchFacetsDto.isEmpty(): Boolean =
    genres.isEmpty() && years.isEmpty() && studios.isEmpty() && people.isEmpty() && tags.isEmpty()

data class WatchLibraryUiState(
    val library: LibraryDto? = null,
    val tabs: List<WatchLibraryTab> = watchLibraryTabsFor(null),
    val tab: WatchLibraryTab = WatchLibraryTab.Items,
    val resolvingTab: Boolean = true,
    val facets: WatchFacetsDto = WatchFacetsDto(),
    val facetsLoading: Boolean = false,
    val facetsFailed: Boolean = false,
    val sort: String = "title",
    val order: String = "asc",
    val genre: String? = null,
    val year: Int? = null,
    val studio: String? = null,
    val person: String? = null,
    val tag: String? = null,
    val itemsTotal: Long? = null,
    val page: PagedUiState<WatchItemCard> = PagedUiState(),
    val seriesPage: PagedUiState<WatchSeriesListItem> = PagedUiState(),
) {
    val activeFilters: List<WatchActiveFilter>
        get() = buildList {
            genre?.let { add(WatchActiveFilter(WatchFilterKey.Genre, WatchFilterKey.Genre.label, it)) }
            year?.let { add(WatchActiveFilter(WatchFilterKey.Year, WatchFilterKey.Year.label, it.toString())) }
            studio?.let { add(WatchActiveFilter(WatchFilterKey.Studio, WatchFilterKey.Studio.label, it)) }
            person?.let { add(WatchActiveFilter(WatchFilterKey.Person, WatchFilterKey.Person.label, it)) }
            tag?.let { add(WatchActiveFilter(WatchFilterKey.Tag, WatchFilterKey.Tag.label, it)) }
        }

    val activeFilterCount: Int get() = activeFilters.size
    val hasActiveFilters: Boolean get() = activeFilterCount > 0
    val unwatched: Boolean get() = tab == WatchLibraryTab.Unwatched
}

private data class ItemsQueryKey(
    val unwatched: Boolean,
    val sort: String,
    val order: String,
    val genre: String?,
    val year: Int?,
    val studio: String?,
    val person: String?,
    val tag: String?,
)

private data class SeriesQueryKey(
    val sort: String,
    val order: String,
    val genre: String?,
    val year: Int?,
    val studio: String?,
    val person: String?,
    val tag: String?,
)

/**
 * Watch library browser with Web-parity contextual tabs:
 * - Series / Anime: Series | Genres & Filters | Unwatched | Items (default: Series)
 * - Films / default: Items | Series | Genres & Filters | Unwatched (default: Items)
 *
 * Requests are sequence-guarded so rapid tab/filter/sort switches never overwrite
 * newer state with stale responses.
 */
@HiltViewModel
class WatchLibraryViewModel @Inject constructor(
    savedStateHandle: SavedStateHandle,
    private val api: VundabarApi,
) : ViewModel() {
    val libraryId: Long = savedStateHandle.get<Long>("libraryId") ?: 0L

    private val _state = MutableStateFlow(WatchLibraryUiState())
    val state: StateFlow<WatchLibraryUiState> = _state.asStateFlow()

    private var itemsRequestSeq = 0L
    private var seriesRequestSeq = 0L
    private var itemsJob: Job? = null
    private var seriesJob: Job? = null
    private var loadedItemsKey: ItemsQueryKey? = null
    private var loadedSeriesKey: SeriesQueryKey? = null

    init {
        loadFacets()
        resolveAndLoadInitial()
    }

    private fun currentItemsKey(unwatched: Boolean): ItemsQueryKey {
        val s = _state.value
        return ItemsQueryKey(unwatched, s.sort, s.order, s.genre, s.year, s.studio, s.person, s.tag)
    }

    private fun currentSeriesKey(): SeriesQueryKey {
        val s = _state.value
        return SeriesQueryKey(watchSeriesSortFor(s.sort), s.order, s.genre, s.year, s.studio, s.person, s.tag)
    }

    private fun resolveAndLoadInitial() {
        viewModelScope.launch {
            val library = try {
                api.watchLibraries().firstOrNull { it.id == libraryId }
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                null
            }
            if (library != null) {
                val defaultTab = defaultWatchLibraryTab(library)
                _state.value = _state.value.copy(
                    library = library,
                    tabs = watchLibraryTabsFor(library),
                    tab = defaultTab,
                    resolvingTab = false,
                )
                if (defaultTab == WatchLibraryTab.Series) {
                    loadSeries(reset = true)
                } else {
                    loadItems(reset = true, unwatched = false)
                }
            } else {
                // Fall back to Web's behavior: fetch page 1 of items and resolve tab from response.library.
                loadItems(reset = true, unwatched = false, applySeriesDefaultOnResolve = true)
            }
        }
    }

    private fun loadFacets() {
        if (_state.value.facetsLoading) return
        _state.value = _state.value.copy(facetsLoading = true, facetsFailed = false)
        viewModelScope.launch {
            try {
                val facets = api.watchFacets(libraryId)
                _state.value = _state.value.copy(facets = facets, facetsLoading = false, facetsFailed = false)
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                _state.value = _state.value.copy(facetsLoading = false, facetsFailed = true)
            }
        }
    }

    fun retryFacets() = loadFacets()

    fun reload() {
        if (_state.value.facets.isEmpty() || _state.value.facetsFailed) {
            loadFacets()
        }
        when (_state.value.tab) {
            WatchLibraryTab.Series -> loadSeries(reset = true)
            WatchLibraryTab.Items -> loadItems(reset = true, unwatched = false)
            WatchLibraryTab.Unwatched -> loadItems(reset = true, unwatched = true)
            WatchLibraryTab.Filters -> loadFacets()
        }
    }

    fun selectTab(tab: WatchLibraryTab) {
        val current = _state.value
        if (current.tab == tab && !current.resolvingTab) return
        _state.value = current.copy(tab = tab, resolvingTab = false)
        when (tab) {
            WatchLibraryTab.Series -> {
                val needsLoad = loadedSeriesKey != currentSeriesKey() || current.seriesPage.error != null
                if (needsLoad) loadSeries(reset = true)
            }
            WatchLibraryTab.Items -> {
                val needsLoad = loadedItemsKey != currentItemsKey(unwatched = false) || current.page.error != null
                if (needsLoad) loadItems(reset = true, unwatched = false)
            }
            WatchLibraryTab.Unwatched -> {
                val needsLoad = loadedItemsKey != currentItemsKey(unwatched = true) || current.page.error != null
                if (needsLoad) loadItems(reset = true, unwatched = true)
            }
            WatchLibraryTab.Filters -> Unit
        }
    }

    fun loadMore() {
        val current = _state.value
        if (current.tab != WatchLibraryTab.Items && current.tab != WatchLibraryTab.Unwatched) return
        if (!current.page.canLoadMore) return
        loadItems(reset = false, unwatched = current.tab == WatchLibraryTab.Unwatched)
    }

    fun loadMoreSeries() {
        val current = _state.value
        if (current.tab != WatchLibraryTab.Series || !current.seriesPage.canLoadMore) return
        loadSeries(reset = false)
    }

    fun selectSort(sort: String) {
        val current = _state.value
        val order = if (sort == current.sort) {
            if (current.order == "asc") "desc" else "asc"
        } else if (sort == "added" || sort == "year" || sort == "rating") {
            "desc"
        } else {
            "asc"
        }
        selectSortOption(sort, order)
    }

    fun selectSortOption(sort: String, order: String) {
        val current = _state.value
        if (current.sort == sort && current.order == order) return
        _state.value = current.copy(sort = sort, order = order)
        loadedItemsKey = null
        loadedSeriesKey = null
        reloadActiveDataTab()
    }

    fun toggleOrder() {
        val current = _state.value
        selectSortOption(current.sort, if (current.order == "asc") "desc" else "asc")
    }

    fun toggleGenre(value: String?) = applyFilterChange { s ->
        s.copy(genre = if (s.genre == value) null else value)
    }

    fun toggleYear(value: Int?) = applyFilterChange { s ->
        s.copy(year = if (s.year == value) null else value)
    }

    fun toggleStudio(value: String?) = applyFilterChange { s ->
        s.copy(studio = if (s.studio == value) null else value)
    }

    fun togglePerson(value: String?) = applyFilterChange { s ->
        s.copy(person = if (s.person == value) null else value)
    }

    fun toggleTag(value: String?) = applyFilterChange { s ->
        s.copy(tag = if (s.tag == value) null else value)
    }

    fun removeFilter(key: WatchFilterKey) = applyFilterChange { s ->
        when (key) {
            WatchFilterKey.Genre -> s.copy(genre = null)
            WatchFilterKey.Year -> s.copy(year = null)
            WatchFilterKey.Studio -> s.copy(studio = null)
            WatchFilterKey.Person -> s.copy(person = null)
            WatchFilterKey.Tag -> s.copy(tag = null)
        }
    }

    fun clearFilters() = applyFilterChange { s ->
        s.copy(genre = null, year = null, studio = null, person = null, tag = null)
    }

    private fun applyFilterChange(transform: (WatchLibraryUiState) -> WatchLibraryUiState) {
        _state.value = transform(_state.value)
        loadedItemsKey = null
        loadedSeriesKey = null
        // On Genres & Filters, wait until the user taps "Show matching titles" (matches Web).
        reloadActiveDataTab()
    }

    private fun reloadActiveDataTab() {
        when (_state.value.tab) {
            WatchLibraryTab.Items -> loadItems(reset = true, unwatched = false)
            WatchLibraryTab.Unwatched -> loadItems(reset = true, unwatched = true)
            WatchLibraryTab.Series -> loadSeries(reset = true)
            WatchLibraryTab.Filters -> Unit
        }
    }

    private fun loadItems(
        reset: Boolean,
        unwatched: Boolean,
        applySeriesDefaultOnResolve: Boolean = false,
    ) {
        val s = _state.value
        val requestKey = currentItemsKey(unwatched)
        val seq = ++itemsRequestSeq
        itemsJob?.cancel()
        val pageState = if (reset) {
            PagedUiState(loading = true, items = emptyList(), nextCursor = null, error = null, endReached = false)
        } else {
            s.page.copy(loadingMore = true, error = null)
        }
        _state.value = s.copy(
            page = pageState,
            itemsTotal = if (reset) null else s.itemsTotal,
        )
        itemsJob = viewModelScope.launch {
            try {
                val query = WatchItemsQuery(
                    sort = requestKey.sort,
                    order = requestKey.order,
                    unwatched = if (requestKey.unwatched) true else null,
                    genre = requestKey.genre,
                    year = requestKey.year,
                    studio = requestKey.studio,
                    person = requestKey.person,
                    tag = requestKey.tag,
                    limit = PAGE_LIMIT,
                    cursor = if (reset) null else s.page.nextCursor,
                )
                val response: WatchItemsPage = api.watchItems(libraryId, query.toQueryMap())
                if (seq != itemsRequestSeq) return@launch
                val cursor = response.nextCursor ?: response.page.nextCursor
                val current = _state.value
                val merged = if (reset) response.items else current.page.items + response.items
                val resolvedLibrary = response.library ?: current.library
                loadedItemsKey = requestKey
                val switchToSeries = applySeriesDefaultOnResolve && isSeriesWatchLibrary(resolvedLibrary)
                _state.value = current.copy(
                    library = resolvedLibrary,
                    tabs = if (applySeriesDefaultOnResolve) watchLibraryTabsFor(resolvedLibrary) else current.tabs,
                    tab = if (switchToSeries) WatchLibraryTab.Series else current.tab,
                    resolvingTab = false,
                    itemsTotal = response.page.total ?: current.itemsTotal,
                    page = PagedUiState(
                        loading = false,
                        loadingMore = false,
                        items = merged,
                        nextCursor = cursor,
                        error = null,
                        endReached = cursor == null,
                    ),
                )
                if (switchToSeries) {
                    loadSeries(reset = true)
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: ApiException) {
                if (seq != itemsRequestSeq) return@launch
                val current = _state.value
                _state.value = current.copy(
                    resolvingTab = false,
                    page = current.page.copy(
                        loading = false,
                        loadingMore = false,
                        error = e.userMessage(),
                    ),
                )
            }
        }
    }

    private fun loadSeries(reset: Boolean) {
        val s = _state.value
        val requestKey = currentSeriesKey()
        val seq = ++seriesRequestSeq
        seriesJob?.cancel()
        val pageState = if (reset) {
            PagedUiState(loading = true, items = emptyList(), nextCursor = null, error = null, endReached = false)
        } else {
            s.seriesPage.copy(loadingMore = true, error = null)
        }
        _state.value = s.copy(seriesPage = pageState)
        seriesJob = viewModelScope.launch {
            try {
                val query = WatchItemsQuery(
                    sort = requestKey.sort,
                    order = requestKey.order,
                    genre = requestKey.genre,
                    year = requestKey.year,
                    studio = requestKey.studio,
                    person = requestKey.person,
                    tag = requestKey.tag,
                    limit = SERIES_PAGE_LIMIT,
                    cursor = if (reset) null else s.seriesPage.nextCursor,
                )
                val response: WatchSeriesPage = api.watchLibrarySeries(libraryId, query.toQueryMap())
                if (seq != seriesRequestSeq) return@launch
                val cursor = response.nextCursor ?: response.page.nextCursor
                val current = _state.value
                val merged = if (reset) response.items else current.seriesPage.items + response.items
                loadedSeriesKey = requestKey
                _state.value = current.copy(
                    library = response.library ?: current.library,
                    tabs = watchLibraryTabsFor(response.library ?: current.library),
                    seriesPage = PagedUiState(
                        loading = false,
                        loadingMore = false,
                        items = merged,
                        nextCursor = cursor,
                        error = null,
                        endReached = cursor == null,
                    ),
                )
            } catch (e: CancellationException) {
                throw e
            } catch (e: ApiException) {
                if (seq != seriesRequestSeq) return@launch
                val current = _state.value
                _state.value = current.copy(
                    seriesPage = current.seriesPage.copy(
                        loading = false,
                        loadingMore = false,
                        error = e.userMessage(),
                    ),
                )
            }
        }
    }

    companion object {
        const val PAGE_LIMIT = 36
        const val SERIES_PAGE_LIMIT = 24
    }
}
