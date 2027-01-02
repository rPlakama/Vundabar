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
// Library browser (albums + tracks, keyset-paginated)
// ---------------------------------------------------------------------------

enum class ListenLibraryTab(val label: String) {
    Albums("Albums"),
    Tracks("Tracks"),
}

data class ListenLibraryUiState(
    val libraryId: Long = 0L,
    val library: LibraryDto? = null,
    val tab: ListenLibraryTab = ListenLibraryTab.Albums,
    val albums: PagedUiState<ListenAlbumCard> = PagedUiState(loading = false),
    val tracks: PagedUiState<ListenTrackCard> = PagedUiState(loading = false),
    val actionError: String? = null,
)

/**
 * Listen library browser with two tabs (Albums / Tracks). Both listings use
 * the server's keyset cursor; requests are sequence-guarded so fast tab
 * switches and load-more taps can never overwrite newer state with a stale
 * response.
 */
@HiltViewModel
class ListenLibraryViewModel @Inject constructor(
    savedStateHandle: SavedStateHandle,
    private val api: VundabarApi,
) : ViewModel() {
    val libraryId: Long = savedStateHandle.get<Long>("libraryId") ?: 0L

    private val _state = MutableStateFlow(ListenLibraryUiState(libraryId = libraryId))
    val state: StateFlow<ListenLibraryUiState> = _state.asStateFlow()

    private var albumsJob: Job? = null
    private var tracksJob: Job? = null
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
        val page = if (tab == ListenLibraryTab.Albums) _state.value.albums else _state.value.tracks
        val neverLoaded = page.items.isEmpty() && page.error == null && !page.endReached &&
            !page.loading && !page.loadingMore
        if (neverLoaded) {
            if (tab == ListenLibraryTab.Albums) loadAlbums(reset = true) else loadTracks(reset = true)
        }
    }

    fun loadAlbums(reset: Boolean = true) {
        val current = _state.value.albums
        if (!reset && (current.loading || current.loadingMore || current.nextCursor == null)) return
        albumsJob?.cancel()
        val seq = ++albumsSeq
        val cursor = if (reset) null else current.nextCursor
        _state.update { it.copy(albums = it.albums.startListenPage(reset), actionError = null) }
        albumsJob = viewModelScope.launch {
            try {
                val page = api.listenLibraryAlbums(libraryId, listenAlbumsQuery(cursor = cursor))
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
        _state.update { it.copy(tracks = it.tracks.startListenPage(reset), actionError = null) }
        tracksJob = viewModelScope.launch {
            try {
                val page = api.listenLibraryTracks(libraryId, listenTracksQuery(cursor = cursor))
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

    fun toggleLike(track: ListenTrackCard) = likes.toggle(track.id, track.liked)

}
