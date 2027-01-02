package dev.vundabar.mobile.feature.listen.ui

import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.vundabar.mobile.core.network.ApiException
import dev.vundabar.mobile.core.network.ConnectivityMonitor
import dev.vundabar.mobile.core.network.PagedUiState
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.LibraryDto
import dev.vundabar.mobile.core.network.dto.ListenAlbumCard
import dev.vundabar.mobile.core.network.dto.ListenArtistCard
import dev.vundabar.mobile.core.network.dto.ListenFacetItem
import dev.vundabar.mobile.core.network.dto.ListenHomeDto
import dev.vundabar.mobile.core.network.dto.ListenLikeRequest
import dev.vundabar.mobile.core.network.dto.ListenTrackCard
import dev.vundabar.mobile.core.network.dto.MediaSpace
import dev.vundabar.mobile.core.network.dto.SseEvent
import javax.inject.Inject
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

// ---------------------------------------------------------------------------
// Home
// ---------------------------------------------------------------------------

data class ListenHomeUiState(
    val loading: Boolean = true,
    val home: ListenHomeDto? = null,
    val selectedLibraryId: Long? = null,
    val albums: List<ListenAlbumCard> = emptyList(),
    val loadingAlbums: Boolean = false,
    val error: String? = null,
    val actionError: String? = null,
)

/** Listen Home shelves: libraries, Continue Listening, recently added albums/tracks. */
@HiltViewModel
class ListenHomeViewModel @Inject constructor(
    private val api: VundabarApi,
    private val connectivity: ConnectivityMonitor,
) : ViewModel() {
    private val _state = MutableStateFlow(ListenHomeUiState())
    val state: StateFlow<ListenHomeUiState> = _state.asStateFlow()
    private var loadJob: Job? = null
    private var lastFetchAtMs: Long = 0L

    private val likes = ListenLikeController(
        scope = viewModelScope,
        submit = { trackId, liked -> api.listenLike(trackId, ListenLikeRequest(liked)) },
        onChanged = { trackId, liked ->
            _state.update { current ->
                val home = current.home ?: return@update current
                current.copy(
                    home = home.copy(
                        recentTracks = home.recentTracks.withTrackLiked(trackId, liked),
                        continueTracks = home.continueTracks.withTrackLiked(trackId, liked),
                    ),
                    actionError = null,
                )
            }
        },
        onError = { message -> _state.update { it.copy(actionError = message) } },
    )

    init {
        load(silent = false)
        viewModelScope.launch {
            connectivity.events.collect { event ->
                if (event is SseEvent.LibraryUpdated && event.space == MediaSpace.Listen) {
                    load(silent = true)
                }
            }
        }
        viewModelScope.launch {
            var wasOnline = connectivity.online.value
            connectivity.online.collect { isOnline ->
                if (isOnline && !wasOnline) load(silent = true)
                wasOnline = isOnline
            }
        }
    }

    /** Refresh after returning to the screen, at most once per [HOME_RESUME_REFRESH_MS]. */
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
                val home = api.listenHome()
                val selectedLib = _state.value.selectedLibraryId
                val targetLib = selectedLib ?: home.libraries.singleOrNull()?.id
                val albums = if (targetLib != null) {
                    runCatching {
                        api.listenLibraryAlbums(targetLib, listenAlbumsQuery(sort = "added", order = "desc", limit = 48)).items
                    }.getOrDefault(home.recentAlbums)
                } else {
                    home.recentAlbums
                }
                _state.value = ListenHomeUiState(
                    loading = false,
                    home = home,
                    selectedLibraryId = selectedLib,
                    albums = albums,
                    error = null,
                )
            } catch (e: CancellationException) {
                throw e
            } catch (e: ApiException) {
                if (!silent || _state.value.home == null) {
                    _state.value = _state.value.copy(loading = false, error = e.userMessage())
                }
            }
        }
    }

    fun selectLibrary(libraryId: Long?) {
        val home = _state.value.home ?: return
        if (libraryId == _state.value.selectedLibraryId) return
        if (libraryId == null) {
            _state.update { it.copy(selectedLibraryId = null, albums = home.recentAlbums, loadingAlbums = false) }
            return
        }
        _state.update { it.copy(selectedLibraryId = libraryId, loadingAlbums = true) }
        viewModelScope.launch {
            try {
                val res = api.listenLibraryAlbums(libraryId, listenAlbumsQuery(sort = "added", order = "desc", limit = 48))
                if (_state.value.selectedLibraryId == libraryId) {
                    _state.update { it.copy(albums = res.items, loadingAlbums = false) }
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: ApiException) {
                if (_state.value.selectedLibraryId == libraryId) {
                    _state.update { it.copy(loadingAlbums = false, actionError = e.userMessage()) }
                }
            }
        }
    }

    fun toggleLike(track: ListenTrackCard) = likes.toggle(track.id, track.liked)


    private companion object {
        const val HOME_RESUME_REFRESH_MS = 1_500L
    }
}

// ---------------------------------------------------------------------------
// Libraries index
// ---------------------------------------------------------------------------

data class ListenLibrariesUiState(
    val loading: Boolean = true,
    val libraries: List<LibraryDto> = emptyList(),
    val error: String? = null,
)

/** Typed Listen (music) libraries accessible to the signed-in account. */
@HiltViewModel
class ListenLibrariesViewModel @Inject constructor(
    private val api: VundabarApi,
) : ViewModel() {
    private val _state = MutableStateFlow(ListenLibrariesUiState())
    val state: StateFlow<ListenLibrariesUiState> = _state.asStateFlow()

    init {
        load()
    }

    fun load() {
        _state.value = _state.value.copy(loading = true, error = null)
        viewModelScope.launch {
            try {
                _state.value = ListenLibrariesUiState(loading = false, libraries = api.listenLibraries(), error = null)
            } catch (e: CancellationException) {
                throw e
            } catch (e: ApiException) {
                _state.value = _state.value.copy(loading = false, error = e.userMessage())
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Library browser (Artists / Albums / Songs / Years / Genres)
// ---------------------------------------------------------------------------

enum class ListenLibraryTab(val label: String) {
    Artists("Artists"),
    Albums("Albums"),
    Songs("Songs"),
    Years("Years"),
    Genres("Genres"),
}

data class ListenFacetListState(
    val loading: Boolean = false,
    val items: List<ListenFacetItem> = emptyList(),
    val error: String? = null,
    val loaded: Boolean = false,
)

data class ListenLibraryUiState(
    val libraryId: Long = 0L,
    val library: LibraryDto? = null,
    val tab: ListenLibraryTab = ListenLibraryTab.Albums,
    val artists: PagedUiState<ListenArtistCard> = PagedUiState(loading = false),
    val albums: PagedUiState<ListenAlbumCard> = PagedUiState(loading = false),
    val tracks: PagedUiState<ListenTrackCard> = PagedUiState(loading = false),
    val years: ListenFacetListState = ListenFacetListState(),
    val genres: ListenFacetListState = ListenFacetListState(),
    val searchQuery: String = "",
    val sortBy: String = "title",
    val sortOrder: String = "asc",
    val likedOnly: Boolean = false,
    val filtersExpanded: Boolean = false,
    val yearFilter: String? = null,
    val genreFilter: String? = null,
    val actionError: String? = null,
) {
    val sortOptions: List<ListenSortOption>
        get() = when (tab) {
            ListenLibraryTab.Artists -> LISTEN_ARTIST_SORTS
            ListenLibraryTab.Albums -> LISTEN_ALBUM_SORTS
            ListenLibraryTab.Songs -> LISTEN_SONG_SORTS
            ListenLibraryTab.Years, ListenLibraryTab.Genres -> emptyList()
        }

    val hasActiveFilters: Boolean
        get() = yearFilter != null || genreFilter != null || (tab == ListenLibraryTab.Songs && likedOnly) || searchQuery.isNotBlank()
}

/**
 * Listen library browser with five tabs: Artists, Albums (default), Songs,
 * Years, Genres. Listings use keyset cursors and sequence guards so fast tab
 * switches and load-more taps can never overwrite newer state with stale data.
 */
@HiltViewModel
class ListenLibraryViewModel @Inject constructor(
    savedStateHandle: SavedStateHandle,
    private val api: VundabarApi,
) : ViewModel() {
    val libraryId: Long = savedStateHandle.get<Long>("libraryId") ?: 0L

    private val _state = MutableStateFlow(ListenLibraryUiState(libraryId = libraryId))
    val state: StateFlow<ListenLibraryUiState> = _state.asStateFlow()

    private var artistsJob: Job? = null
    private var albumsJob: Job? = null
    private var tracksJob: Job? = null
    private var artistsSeq = 0L
    private var albumsSeq = 0L
    private var tracksSeq = 0L

    private val likes = ListenLikeController(
        scope = viewModelScope,
        submit = { trackId, liked -> api.listenLike(trackId, ListenLikeRequest(liked)) },
        onChanged = { trackId, liked ->
            _state.update { current ->
                current.copy(
                    tracks = current.tracks.copy(items = current.tracks.items.withTrackLiked(trackId, liked)),
                    actionError = null,
                )
            }
        },
        onError = { message -> _state.update { it.copy(actionError = message) } },
    )

    init {
        loadAlbums(reset = true)
        loadYears()
        loadGenres()
    }

    fun selectTab(tab: ListenLibraryTab) {
        if (tab == _state.value.tab) return
        val targetOptions = when (tab) {
            ListenLibraryTab.Artists -> LISTEN_ARTIST_SORTS
            ListenLibraryTab.Albums -> LISTEN_ALBUM_SORTS
            ListenLibraryTab.Songs -> LISTEN_SONG_SORTS
            ListenLibraryTab.Years, ListenLibraryTab.Genres -> emptyList()
        }
        val defaults = targetOptions.firstOrNull()
        val keepSort = defaults != null && targetOptions.any { it.value == _state.value.sortBy }
        _state.update {
            it.copy(
                tab = tab,
                sortBy = if (keepSort || defaults == null) it.sortBy else defaults.value,
                sortOrder = if (keepSort || defaults == null) it.sortOrder else defaults.defaultOrder,
            )
        }
        if (_state.value.hasActiveFilters && targetOptions.isNotEmpty()) {
            reloadCurrentSearchableTab()
        } else {
            reloadActiveTabIfNeeded()
        }
    }

    private fun reloadActiveTabIfNeeded() {
        val s = _state.value
        when (s.tab) {
            ListenLibraryTab.Artists -> if (s.artists.items.isEmpty() && s.artists.error == null && !s.artists.endReached && !s.artists.loading) {
                loadArtists(reset = true)
            }
            ListenLibraryTab.Albums -> if (s.albums.items.isEmpty() && s.albums.error == null && !s.albums.endReached && !s.albums.loading) {
                loadAlbums(reset = true)
            }
            ListenLibraryTab.Songs -> if (s.tracks.items.isEmpty() && s.tracks.error == null && !s.tracks.endReached && !s.tracks.loading) {
                loadTracks(reset = true)
            }
            ListenLibraryTab.Years -> if (!s.years.loaded && !s.years.loading) loadYears()
            ListenLibraryTab.Genres -> if (!s.genres.loaded && !s.genres.loading) loadGenres()
        }
    }

    private fun reloadCurrentSearchableTab() {
        when (_state.value.tab) {
            ListenLibraryTab.Artists -> loadArtists(reset = true)
            ListenLibraryTab.Albums -> loadAlbums(reset = true)
            ListenLibraryTab.Songs -> loadTracks(reset = true)
            ListenLibraryTab.Years, ListenLibraryTab.Genres -> Unit
        }
    }

    fun toggleFiltersPanel() {
        _state.update { it.copy(filtersExpanded = !it.filtersExpanded) }
    }

    fun updateSearchQuery(query: String) {
        _state.update { it.copy(searchQuery = query) }
    }

    fun applySearch() {
        reloadCurrentSearchableTab()
    }

    fun selectSort(option: ListenSortOption) {
        _state.update { it.copy(sortBy = option.value, sortOrder = option.defaultOrder) }
        reloadCurrentSearchableTab()
    }

    fun toggleSortOrder() {
        _state.update { it.copy(sortOrder = if (it.sortOrder == "desc") "asc" else "desc") }
        reloadCurrentSearchableTab()
    }

    fun setLikedOnly(enabled: Boolean) {
        _state.update { it.copy(likedOnly = enabled) }
        loadTracks(reset = true)
    }

    fun filterByYear(year: String) {
        _state.update { it.copy(yearFilter = year, genreFilter = null, tab = ListenLibraryTab.Albums) }
        loadAlbums(reset = true)
        loadTracks(reset = true)
    }

    fun setYearFilter(year: String?) {
        _state.update { it.copy(yearFilter = year) }
        loadAlbums(reset = true)
        loadTracks(reset = true)
    }

    fun filterByGenre(genre: String) {
        _state.update { it.copy(genreFilter = genre, yearFilter = null, tab = ListenLibraryTab.Albums) }
        loadAlbums(reset = true)
        loadTracks(reset = true)
    }

    fun setGenreFilter(genre: String?) {
        _state.update { it.copy(genreFilter = genre) }
        loadAlbums(reset = true)
        loadTracks(reset = true)
    }

    fun clearFilters() {
        val def = when (_state.value.tab) {
            ListenLibraryTab.Artists -> LISTEN_ARTIST_SORTS.first()
            ListenLibraryTab.Albums -> LISTEN_ALBUM_SORTS.first()
            ListenLibraryTab.Songs -> LISTEN_SONG_SORTS.first()
            ListenLibraryTab.Years, ListenLibraryTab.Genres -> LISTEN_ALBUM_SORTS.first()
        }
        _state.update {
            it.copy(
                yearFilter = null,
                genreFilter = null,
                searchQuery = "",
                likedOnly = false,
                sortBy = def.value,
                sortOrder = def.defaultOrder,
            )
        }
        loadArtists(reset = true)
        loadAlbums(reset = true)
        loadTracks(reset = true)
    }

    fun loadArtists(reset: Boolean = true) {
        val current = _state.value.artists
        if (!reset && (current.loading || current.loadingMore || current.nextCursor == null)) return
        artistsJob?.cancel()
        val seq = ++artistsSeq
        val cursor = if (reset) null else current.nextCursor
        val s = _state.value
        val sort = s.sortBy.takeIf { v -> LISTEN_ARTIST_SORTS.any { it.value == v } } ?: "name"
        val order = s.sortOrder
        val q = s.searchQuery
        _state.update { it.copy(artists = it.artists.startListenPage(reset), actionError = null) }
        artistsJob = viewModelScope.launch {
            try {
                val page = api.listenLibraryArtists(
                    libraryId,
                    listenArtistsQuery(cursor = cursor, sort = sort, order = order, q = q),
                )
                if (seq != artistsSeq) return@launch
                _state.update {
                    it.copy(
                        library = page.library,
                        artists = it.artists.applyListenPage(page.items, page.nextCursor),
                    )
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: ApiException) {
                if (seq != artistsSeq) return@launch
                _state.update { it.copy(artists = it.artists.failListenPage(e.userMessage())) }
            }
        }
    }

    fun loadMoreArtists() = loadArtists(reset = false)

    fun loadAlbums(reset: Boolean = true) {
        val current = _state.value.albums
        if (!reset && (current.loading || current.loadingMore || current.nextCursor == null)) return
        albumsJob?.cancel()
        val seq = ++albumsSeq
        val cursor = if (reset) null else current.nextCursor
        val s = _state.value
        val sort = s.sortBy.takeIf { v -> LISTEN_ALBUM_SORTS.any { it.value == v } } ?: "title"
        val order = s.sortOrder
        val q = s.searchQuery
        val year = s.yearFilter
        val genre = s.genreFilter
        _state.update { it.copy(albums = it.albums.startListenPage(reset), actionError = null) }
        albumsJob = viewModelScope.launch {
            try {
                val page = api.listenLibraryAlbums(
                    libraryId,
                    listenAlbumsQuery(cursor = cursor, sort = sort, order = order, q = q, year = year, genre = genre),
                )
                if (seq != albumsSeq) return@launch
                _state.update {
                    it.copy(
                        library = page.library,
                        albums = it.albums.applyListenPage(page.items, page.nextCursor),
                    )
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: ApiException) {
                if (seq != albumsSeq) return@launch
                _state.update { it.copy(albums = it.albums.failListenPage(e.userMessage())) }
            }
        }
    }

    fun loadMoreAlbums() = loadAlbums(reset = false)

    fun loadTracks(reset: Boolean = true) {
        val current = _state.value.tracks
        if (!reset && (current.loading || current.loadingMore || current.nextCursor == null)) return
        tracksJob?.cancel()
        val seq = ++tracksSeq
        val cursor = if (reset) null else current.nextCursor
        val s = _state.value
        val sort = s.sortBy.takeIf { v -> LISTEN_SONG_SORTS.any { it.value == v } } ?: "title"
        val order = s.sortOrder
        val q = s.searchQuery
        val year = s.yearFilter
        val genre = s.genreFilter
        val liked = if (s.likedOnly) true else null
        _state.update { it.copy(tracks = it.tracks.startListenPage(reset), actionError = null) }
        tracksJob = viewModelScope.launch {
            try {
                val page = api.listenLibraryTracks(
                    libraryId,
                    listenTracksQuery(
                        cursor = cursor,
                        sort = sort,
                        order = order,
                        q = q,
                        year = year,
                        genre = genre,
                        liked = liked,
                    ),
                )
                if (seq != tracksSeq) return@launch
                _state.update {
                    it.copy(
                        library = page.library,
                        tracks = it.tracks.applyListenPage(page.items, page.nextCursor),
                    )
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: ApiException) {
                if (seq != tracksSeq) return@launch
                _state.update { it.copy(tracks = it.tracks.failListenPage(e.userMessage())) }
            }
        }
    }

    fun loadMoreTracks() = loadTracks(reset = false)

    fun loadYears() {
        _state.update { it.copy(years = ListenFacetListState(loading = true)) }
        viewModelScope.launch {
            try {
                val res = api.listenLibraryYears(libraryId)
                _state.update { it.copy(years = ListenFacetListState(loading = false, items = res.items, loaded = true)) }
            } catch (e: CancellationException) {
                throw e
            } catch (e: ApiException) {
                _state.update { it.copy(years = ListenFacetListState(loading = false, error = e.userMessage())) }
            }
        }
    }

    fun loadGenres() {
        _state.update { it.copy(genres = ListenFacetListState(loading = true)) }
        viewModelScope.launch {
            try {
                val res = api.listenLibraryGenres(libraryId)
                _state.update { it.copy(genres = ListenFacetListState(loading = false, items = res.items, loaded = true)) }
            } catch (e: CancellationException) {
                throw e
            } catch (e: ApiException) {
                _state.update { it.copy(genres = ListenFacetListState(loading = false, error = e.userMessage())) }
            }
        }
    }

    fun toggleLike(track: ListenTrackCard) = likes.toggle(track.id, track.liked)
}
