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
                _state.value = ListenHomeUiState(loading = false, home = home, error = null)
            } catch (e: CancellationException) {
                throw e
            } catch (e: ApiException) {
                if (!silent || _state.value.home == null) {
                    _state.value = _state.value.copy(loading = false, error = e.userMessage())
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
    val yearFilter: String? = null,
    val genreFilter: String? = null,
    val actionError: String? = null,
)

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
    }

    fun selectTab(tab: ListenLibraryTab) {
        if (tab == _state.value.tab) return
        _state.update { it.copy(tab = tab) }
        val s = _state.value
        when (tab) {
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

    fun filterByYear(year: String) {
        _state.update { it.copy(yearFilter = year, genreFilter = null, tab = ListenLibraryTab.Albums) }
        loadAlbums(reset = true)
        loadTracks(reset = true)
    }

    fun filterByGenre(genre: String) {
        _state.update { it.copy(genreFilter = genre, yearFilter = null, tab = ListenLibraryTab.Albums) }
        loadAlbums(reset = true)
        loadTracks(reset = true)
    }

    fun clearFilters() {
        _state.update { it.copy(yearFilter = null, genreFilter = null) }
        loadAlbums(reset = true)
        loadTracks(reset = true)
    }

    fun loadArtists(reset: Boolean = true) {
        val current = _state.value.artists
        if (!reset && (current.loading || current.loadingMore || current.nextCursor == null)) return
        artistsJob?.cancel()
        val seq = ++artistsSeq
        val cursor = if (reset) null else current.nextCursor
        _state.update { it.copy(artists = it.artists.startListenPage(reset), actionError = null) }
        artistsJob = viewModelScope.launch {
            try {
                val page = api.listenLibraryArtists(libraryId, listenArtistsQuery(cursor = cursor))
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
        val year = _state.value.yearFilter
        val genre = _state.value.genreFilter
        _state.update { it.copy(albums = it.albums.startListenPage(reset), actionError = null) }
        albumsJob = viewModelScope.launch {
            try {
                val page = api.listenLibraryAlbums(
                    libraryId,
                    listenAlbumsQuery(cursor = cursor, year = year, genre = genre),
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
        val year = _state.value.yearFilter
        val genre = _state.value.genreFilter
        _state.update { it.copy(tracks = it.tracks.startListenPage(reset), actionError = null) }
        tracksJob = viewModelScope.launch {
            try {
                val page = api.listenLibraryTracks(
                    libraryId,
                    listenTracksQuery(cursor = cursor, year = year, genre = genre),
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
