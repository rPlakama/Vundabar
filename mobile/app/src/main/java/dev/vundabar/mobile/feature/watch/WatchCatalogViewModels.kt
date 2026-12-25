package dev.vundabar.mobile.feature.watch

import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.vundabar.mobile.core.network.ApiException
import dev.vundabar.mobile.core.network.PagedUiState
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.LibraryDto
import dev.vundabar.mobile.core.network.dto.WatchFacetsDto
import dev.vundabar.mobile.core.network.dto.WatchHomeDto
import dev.vundabar.mobile.core.network.dto.WatchItemCard
import dev.vundabar.mobile.core.network.dto.WatchItemsPage
import dev.vundabar.mobile.core.network.dto.WatchItemsQuery
import javax.inject.Inject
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
) : ViewModel() {
    private val _state = MutableStateFlow(WatchHomeUiState())
    val state: StateFlow<WatchHomeUiState> = _state.asStateFlow()

    init {
        load()
    }

    fun load() {
        _state.value = _state.value.copy(loading = true, error = null)
        viewModelScope.launch {
            try {
                val home = api.watchHome()
                _state.value = WatchHomeUiState(loading = false, home = home, error = null)
            } catch (e: ApiException) {
                _state.value = _state.value.copy(loading = false, error = e.userMessage())
            }
        }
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

data class WatchLibraryUiState(
    val library: LibraryDto? = null,
    val facets: WatchFacetsDto = WatchFacetsDto(),
    val sort: String = "title",
    val order: String = "asc",
    val unwatched: Boolean = false,
    val genre: String? = null,
    val year: Int? = null,
    val studio: String? = null,
    val person: String? = null,
    val tag: String? = null,
    val page: PagedUiState<WatchItemCard> = PagedUiState(),
) {
    val hasActiveFilters: Boolean
        get() = unwatched || genre != null || year != null || studio != null || person != null || tag != null
}

/**
 * Watch library grid with facets + keyset pagination (simple cursor paging;
 * load-more is triggered near the grid end). Filter/sort changes reset the
 * cursor and reload page one.
 */
@HiltViewModel
class WatchLibraryViewModel @Inject constructor(
    savedStateHandle: SavedStateHandle,
    private val api: VundabarApi,
) : ViewModel() {
    val libraryId: Long = savedStateHandle.get<Long>("libraryId") ?: 0L

    private val _state = MutableStateFlow(WatchLibraryUiState())
    val state: StateFlow<WatchLibraryUiState> = _state.asStateFlow()

    init {
        loadFacets()
        load(reset = true)
    }

    private fun loadFacets() {
        viewModelScope.launch {
            runCatching { api.watchFacets(libraryId) }
                .onSuccess { facets -> _state.value = _state.value.copy(facets = facets) }
        }
    }

    fun reload() {
        loadFacets()
        load(reset = true)
    }

    fun loadMore() {
        val current = _state.value.page
        if (!current.canLoadMore) return
        load(reset = false)
    }

    fun selectSort(sort: String) {
        if (sort == _state.value.sort) {
            toggleOrder()
            return
        }
        val order = if (sort == "added") "desc" else "asc"
        _state.value = _state.value.copy(sort = sort, order = order)
        load(reset = true)
    }

    fun toggleOrder() {
        val next = if (_state.value.order == "asc") "desc" else "asc"
        _state.value = _state.value.copy(order = next)
        load(reset = true)
    }

    fun toggleUnwatched() {
        _state.value = _state.value.copy(unwatched = !_state.value.unwatched)
        load(reset = true)
    }

    fun toggleGenre(value: String?) {
        _state.value = _state.value.copy(genre = if (_state.value.genre == value) null else value)
        load(reset = true)
    }

    fun toggleYear(value: Int?) {
        _state.value = _state.value.copy(year = if (_state.value.year == value) null else value)
        load(reset = true)
    }

    fun toggleStudio(value: String?) {
        _state.value = _state.value.copy(studio = if (_state.value.studio == value) null else value)
        load(reset = true)
    }

    fun togglePerson(value: String?) {
        _state.value = _state.value.copy(person = if (_state.value.person == value) null else value)
        load(reset = true)
    }

    fun toggleTag(value: String?) {
        _state.value = _state.value.copy(tag = if (_state.value.tag == value) null else value)
        load(reset = true)
    }

    fun clearFilters() {
        _state.value = _state.value.copy(
            unwatched = false,
            genre = null,
            year = null,
            studio = null,
            person = null,
            tag = null,
        )
        load(reset = true)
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
                val query = WatchItemsQuery(
                    sort = s.sort,
                    order = s.order,
                    unwatched = if (s.unwatched) true else null,
                    genre = s.genre,
                    year = s.year,
                    studio = s.studio,
                    person = s.person,
                    tag = s.tag,
                    limit = PAGE_LIMIT,
                    cursor = if (reset) null else s.page.nextCursor,
                )
                val response: WatchItemsPage = api.watchItems(libraryId, query.toQueryMap())
                val cursor = response.nextCursor ?: response.page.nextCursor
                val current = _state.value
                val merged = if (reset) response.items else current.page.items + response.items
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
                    page = current.page.copy(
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
    }
}
